//! Any-vendor GPU readings on Windows without vendor tools.
//!
//! This is the Rust port of the original agent's `WindowsGpu.cs`: the
//! graphics kernel (D3DKMT) names the adapters and reports temperature,
//! memory clock, fan and power; the `GPU Engine` and `GPU Adapter Memory`
//! performance counters report load and memory in use. Task Manager reads
//! the same sources, so AMD, Intel and NVIDIA all work.

use super::pdh::{self, Query};
use crate::{looks_integrated, temp_max_from_caps, vendor_of_name, GpuInfo};
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

static INSTANCE: OnceLock<Mutex<WindowsGpu>> = OnceLock::new();

/// One reading of every hardware adapter (software and indirect-display
/// adapters are left out). The first call primes the rate counters.
pub(super) fn sample() -> Vec<GpuInfo> {
    let gpu = INSTANCE.get_or_init(|| Mutex::new(WindowsGpu::new()));
    let mut gpu = gpu.lock().unwrap_or_else(|e| e.into_inner());
    gpu.sample()
}

struct WindowsGpu {
    adapters: Vec<Adapter>,
    enumerated_at: Option<Instant>,
    query: Option<Query>,
    engine: isize,
    dedicated: isize,
    shared: isize,
    primed: bool,
}

struct Adapter {
    handle: u32,
    luid: String,
    name: String,
    vendor: Option<String>,
    integrated: bool,
    dedicated_gb: Option<f64>,
    shared_gb: Option<f64>,
    driver: Option<String>,
    temp_max: Option<f64>,
    has_fan: bool,
}

struct Perf {
    temp: Option<f64>,
    mem_clock: Option<f64>,
    power_pct: Option<f64>,
    fan_rpm: Option<f64>,
}

impl WindowsGpu {
    fn new() -> Self {
        // English counter names: the localised ones differ per Windows language.
        let query = Query::open();
        let (engine, dedicated, shared) = match &query {
            Some(query) => (
                query
                    .add(r"\GPU Engine(*)\Utilization Percentage")
                    .unwrap_or(0),
                query
                    .add(r"\GPU Adapter Memory(*)\Dedicated Usage")
                    .unwrap_or(0),
                query.add(r"\GPU Adapter Memory(*)\Shared Usage").unwrap_or(0),
            ),
            None => (0, 0, 0),
        };
        Self {
            adapters: Vec::new(),
            enumerated_at: None,
            query,
            engine,
            dedicated,
            shared,
            primed: false,
        }
    }

    fn sample(&mut self) -> Vec<GpuInfo> {
        // The adapter set rarely changes (driver update, eGPU); re-read it
        // every five minutes.
        if self
            .enumerated_at
            .map_or(true, |at| at.elapsed() > Duration::from_secs(300))
        {
            self.enumerate();
        }

        let mut util: HashMap<String, f64> = HashMap::new();
        let mut dedicated: HashMap<String, f64> = HashMap::new();
        let mut shared: HashMap<String, f64> = HashMap::new();
        let collected = self
            .query
            .as_ref()
            .is_some_and(|query| query.collect());
        if collected && self.primed {
            // Load per engine summed over the processes using it; the
            // adapter's load is its busiest engine.
            let mut engines: HashMap<(String, u32, u32), f64> = HashMap::new();
            for (instance, value) in pdh::values(self.engine) {
                if let Some((luid, phys, eng)) = instance_key(&instance) {
                    *engines.entry((luid, phys, eng)).or_insert(0.0) += value;
                }
            }
            for ((luid, _, _), value) in engines {
                let slot = util.entry(luid).or_insert(0.0);
                *slot = slot.max(value.min(100.0));
            }
            for (instance, value) in pdh::values(self.dedicated) {
                if let Some((luid, _, _)) = instance_key(&instance) {
                    *dedicated.entry(luid).or_insert(0.0) += value;
                }
            }
            for (instance, value) in pdh::values(self.shared) {
                if let Some((luid, _, _)) = instance_key(&instance) {
                    *shared.entry(luid).or_insert(0.0) += value;
                }
            }
        }
        self.primed = true; // the first collection has nothing to compare with

        let mut list = Vec::new();
        for adapter in &self.adapters {
            let perf = perf_data(adapter.handle);
            list.push(GpuInfo {
                name: adapter.name.clone(),
                util: util.get(&adapter.luid).map(|v| round1(*v)),
                temp: perf.as_ref().and_then(|p| p.temp),
                power: None,
                power_limit: None,
                vram_used: dedicated
                    .get(&adapter.luid)
                    .map(|bytes| round2(bytes / GIB)),
                vram_total: adapter.dedicated_gb,
                fan: None,
                clock: None,
                vendor: adapter.vendor.clone(),
                source: Some("windows".into()),
                integrated: adapter.integrated,
                hot_spot: None,
                mem_temp: None,
                mem_clock: perf.as_ref().and_then(|p| p.mem_clock),
                shared_used: shared.get(&adapter.luid).map(|bytes| round2(bytes / GIB)),
                shared_total: adapter.shared_gb,
                power_pct: perf.as_ref().and_then(|p| p.power_pct),
                fan_rpm: if adapter.has_fan {
                    perf.as_ref().and_then(|p| p.fan_rpm)
                } else {
                    None
                },
                temp_max: adapter.temp_max,
                driver: adapter.driver.clone(),
            });
        }
        list
    }

    fn enumerate(&mut self) {
        self.enumerated_at = Some(Instant::now());
        self.close_adapters();
        let drivers = driver_versions();
        let mut buffer = vec![AdapterInfo::default(); 32];
        let mut enumeration = EnumAdapters2 {
            num_adapters: buffer.len() as u32,
            p_adapters: buffer.as_mut_ptr(),
        };
        if unsafe { D3DKMTEnumAdapters2(&mut enumeration) } != 0 {
            return;
        }
        let count = (enumeration.num_adapters as usize).min(buffer.len());
        for info in buffer.into_iter().take(count) {
            let mut type_buffer = [0u8; 4];
            let _ = query_adapter(info.h_adapter, 15 /* ADAPTERTYPE */, &mut type_buffer);
            let adapter_type = read_u32(&type_buffer, 0);
            let mut ids = [0u8; 28];
            let _ = query_adapter(
                info.h_adapter,
                31, /* PHYSICALADAPTERDEVICEIDS */
                &mut ids,
            );
            let vendor_id = read_u32(&ids, 4);
            let software = adapter_type & (1 << 2) != 0;
            let indirect = adapter_type & (1 << 6) != 0;
            let renders = adapter_type & 1 != 0;
            if software || indirect || !renders || vendor_id == 0x1414 {
                close_adapter(info.h_adapter);
                continue;
            }

            let mut registry = [0u8; 4 * 260 * 2];
            let mut name = "GPU".to_string();
            if query_adapter(
                info.h_adapter,
                8, /* ADAPTERREGISTRYINFO */
                &mut registry,
            ) == 0
            {
                let parsed = pdh::utf16z(&registry[..260 * 2]).trim().to_string();
                if !parsed.is_empty() {
                    name = parsed;
                }
            }

            let mut segments = [0u8; 24];
            let segments_ok = query_adapter(
                info.h_adapter,
                3, /* GETSEGMENTSIZE */
                &mut segments,
            ) == 0;
            let dedicated_bytes = read_u64(&segments, 0);
            let shared_bytes = read_u64(&segments, 16);

            let mut caps = [0u8; 40];
            let caps_ok = query_adapter(
                info.h_adapter,
                63, /* ADAPTERPERFDATA_CAPS */
                &mut caps,
            ) == 0;
            let max_fan = read_u32(&caps, 24);
            let temp_max = if caps_ok {
                temp_max_from_caps(read_u32(&caps, 28))
            } else {
                None
            };
            let hybrid_integrated = adapter_type & (1 << 5) != 0;
            let vendor = vendor_of_id(vendor_id).or_else(|| vendor_of_name(&name));

            self.adapters.push(Adapter {
                handle: info.h_adapter,
                luid: format!("{:08x}_{:08x}", info.luid_high as u32, info.luid_low),
                integrated: hybrid_integrated || looks_integrated(&name),
                dedicated_gb: if segments_ok && dedicated_bytes > 0 {
                    Some(round2(dedicated_bytes as f64 / GIB))
                } else {
                    None
                },
                shared_gb: if segments_ok && shared_bytes > 0 {
                    Some(round2(shared_bytes as f64 / GIB))
                } else {
                    None
                },
                driver: drivers.get(&name.to_lowercase()).cloned(),
                temp_max,
                has_fan: caps_ok && max_fan > 0,
                vendor,
                name,
            });
        }
    }

    fn close_adapters(&mut self) {
        for adapter in self.adapters.drain(..) {
            close_adapter(adapter.handle);
        }
    }
}

impl Drop for WindowsGpu {
    fn drop(&mut self) {
        self.close_adapters();
    }
}

fn perf_data(handle: u32) -> Option<Perf> {
    let mut buffer = [0u8; 64];
    if query_adapter(handle, 62 /* ADAPTERPERFDATA */, &mut buffer) != 0 {
        return None;
    }
    let mem_hz = read_u64(&buffer, 8);
    let fan = read_u32(&buffer, 48);
    let power = read_u32(&buffer, 52);
    let temp = read_u32(&buffer, 56);
    Some(Perf {
        temp: if temp > 0 && temp < 2000 {
            Some(round1(temp as f64 / 10.0))
        } else {
            None
        },
        mem_clock: if mem_hz > 0 {
            Some((mem_hz as f64 / 1e6).round())
        } else {
            None
        },
        power_pct: if power > 0 && power <= 2000 {
            Some(round1(power as f64 / 10.0))
        } else {
            None
        },
        fan_rpm: Some(fan as f64),
    })
}

fn query_adapter(handle: u32, kind: i32, data: &mut [u8]) -> u32 {
    let mut query = QueryAdapterInfo {
        h_adapter: handle,
        type_: kind,
        p_private_driver_data: data.as_mut_ptr() as *mut c_void,
        private_driver_data_size: data.len() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&mut query) }
}

fn close_adapter(handle: u32) {
    let mut handle = handle;
    unsafe {
        D3DKMTCloseAdapter(&mut handle);
    }
}

fn instance_key(instance: &str) -> Option<(String, u32, u32)> {
    let lower = instance.to_ascii_lowercase();
    let mut parts = lower.split('_');
    let mut high = None;
    let mut low = None;
    let mut phys = 0u32;
    let mut eng = 0u32;
    while let Some(part) = parts.next() {
        match part {
            "luid" => {
                high = parts.next().and_then(parse_hex);
                low = parts.next().and_then(parse_hex);
            }
            "phys" => {
                phys = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "eng" => {
                eng = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            _ => {}
        }
    }
    Some((format!("{:08x}_{:08x}", high?, low?), phys, eng))
}

fn parse_hex(value: &str) -> Option<u32> {
    u32::from_str_radix(value.trim_start_matches("0x"), 16).ok()
}

fn vendor_of_id(id: u32) -> Option<String> {
    match id {
        0x10de => Some("nvidia".into()),
        0x1002 | 0x1022 => Some("amd".into()),
        0x8086 => Some("intel".into()),
        0x106b => Some("apple".into()),
        0x5143 => Some("qualcomm".into()),
        _ => None,
    }
}

/// The installed driver version per adapter name, from the display class key.
fn driver_versions() -> HashMap<String, String> {
    let script = r#"
$out = @(Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}' -ErrorAction SilentlyContinue |
  Where-Object { $_.PSChildName -match '^\d{4}$' } |
  ForEach-Object {
    $d = $_.GetValue('DriverDesc'); $v = $_.GetValue('DriverVersion')
    if ($d -and $v) { [pscustomobject]@{ desc = ([string]$d).Trim(); ver = [string]$v } }
  })
if ($out.Count -eq 0) { '[]' } else { $out | ConvertTo-Json -Compress -Depth 3 }
"#;
    let text = super::ps_blocking(script);
    let mut map = HashMap::new();
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return map;
    };
    let items: Vec<&Value> = match &value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(_) => vec![&value],
        _ => Vec::new(),
    };
    for item in items {
        let desc = item.get("desc").and_then(Value::as_str).unwrap_or("").trim();
        let version = item.get("ver").and_then(Value::as_str).unwrap_or("").trim();
        if !desc.is_empty() && !version.is_empty() {
            map.insert(desc.to_lowercase(), version.to_string());
        }
    }
    map
}

fn read_u32(buffer: &[u8], offset: usize) -> u32 {
    buffer
        .get(offset..offset + 4)
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0)
}

fn read_u64(buffer: &[u8], offset: usize) -> u64 {
    buffer
        .get(offset..offset + 8)
        .and_then(|slice| slice.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdapterInfo {
    h_adapter: u32,
    luid_low: u32,
    luid_high: i32,
    num_of_sources: u32,
    preferred_display_source: i32,
}

#[repr(C)]
struct EnumAdapters2 {
    num_adapters: u32,
    p_adapters: *mut AdapterInfo,
}

#[repr(C)]
struct QueryAdapterInfo {
    h_adapter: u32,
    type_: i32,
    p_private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(enumeration: *mut EnumAdapters2) -> u32;
    fn D3DKMTQueryAdapterInfo(query: *mut QueryAdapterInfo) -> u32;
    fn D3DKMTCloseAdapter(handle: *mut u32) -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_key_parses_task_manager_names() {
        let key = instance_key("pid_1234_luid_0x00000000_0x0001C621_phys_0_eng_3_engtype_3D")
            .unwrap();
        assert_eq!(key, ("00000000_0001c621".to_string(), 0, 3));
        let memory = instance_key("luid_0x00000000_0x0001C621_phys_0").unwrap();
        assert_eq!(memory, ("00000000_0001c621".to_string(), 0, 0));
        assert!(instance_key("not a gpu instance").is_none());
    }

    #[test]
    fn utf16z_stops_at_the_first_nul() {
        let mut bytes = vec![0u8; 8];
        bytes[0] = b'G';
        bytes[1] = 0;
        bytes[2] = b'P';
        bytes[3] = 0;
        assert_eq!(pdh::utf16z(&bytes), "GP");
    }
}
