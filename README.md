# PhoneBox Rust

Reescritura en **Rust** del agente de escritorio de [PhoneBox](https://github.com/ersinkoc/phonebox), manteniendo el mismo protocolo, el mismo panel web y la misma app Android. Objetivo: **menos consumo y más velocidad**, con soporte nativo para Windows y CachyOS/Arch Linux.

> Repo de referencia: `ersinkoc/phonebox` @ `f1f74cd`. Este proyecto no modify el APK ni los assets del panel: los reutiliza byte a byte.

## Qué se reutiliza del proyecto original

- `android/app/src/main/assets/www/**` — panel JS/HTML/CSS y locales (embebidos en el binario).
- `agent/PhoneBox.Agent/settings.html`, `widgets.json`, `templates.json`, `phonebox.ico` (embebidos).
- El APK sin cambios: se conservan el pin TLS, la clave Bearer, las cabeceras `X-PhoneBox-*` y el json del protocolo.

## Arquitectura

| Crate | Función |
|---|---|
| `phonebox-config` | `config.json` como `serde_json::Value`; JSONC (comentarios/comas finales), versionado por mtime como texto, `.bak`, 0600 en Unix, UTF‑8 sin BOM. |
| `phonebox-security` | Certificado ECDSA P‑256 autofirmado, pin SHA‑256 del DER, tokens aleatorios, comparación en tiempo constante. |
| `phonebox-adb` | Descubrimiento de dispositivos, `adb reverse`, clave USB, escritura del pin, wake/launch, instalación del APK. |
| `phonebox-platform` | Capa `#[cfg(windows)]` / `#[cfg(linux)]`: CPU/RAM/GPU/discos/red/procesos, audio y media, Control Deck. |
| `phonebox-lan` | Allow-list exacta de `Lan.cs`/`UsbLink.cs`, emparejamiento por QR, tokens teléfono/webhook separados. |
| `phonebox-agent` | Servidor axum: UI, `/api/*`, `/agent/api/*`, SSE, listeners HTTP 8765, USB TLS y LAN TLS 8766. |

## Mejoras de consumo

- Un único binario nativo: **~12 MB**, **~9 MB RAM** en reposo (frente al agente .NET auto-contenido).
- Perfil release: `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.
- Sin runtime .NET, sin tray WinForms; los watchers son tareas `tokio`.
- Assets embebidos en el ejecutable: no hay archivos sueltos que cargar en runtime.

## Compilación y pruebas

```sh
cargo test --workspace
cargo build --release --workspace
target/release/phonebox-agent --port 8765
```

Tests migrados del original (11): pin del certificado, Bearer exacto, allow-list LAN/USB, `X-Config-Version`, UTF‑8 sin BOM, emparejamiento y QR.

Opciones CLI: `--config <ruta>`, `--port <puerto>`, `--usb-port <puerto>`, `--print-install-dir`.

## Windows

1. Copia `target\release\phonebox-agent.exe`.
2. El agente lee `%APPDATA%\PhoneBox\config.json` y guarda el certificado en `%LOCALAPPDATA%\PhoneBox`.
3. Abre <http://127.0.0.1:8765>. El inicio automático existente apunta a `PhoneBoxAgent.exe`; conserva ese nombre al sustituirlo.

## CachyOS / Arch Linux

Instalación rápida:

```sh
./packaging/cachyos/install.sh
```

O con `makepkg` desde `packaging/cachyos/` (copia el workspace en `../../`):

```sh
makepkg -si
systemctl --user enable --now phonebox-agent
```

Dependencias: `android-tools`, `libpulse`, `playerctl`, `xdotool`; en Wayland añade `ydotool`/`wtype`. Config: `~/.config/PhoneBox/config.json`, datos: `~/.local/share/PhoneBox`.

El agente crea en el primer arranque las claves `lan.token` y `lan.webhookToken`, y escucha HTTPS en `0.0.0.0:8766` solo si `lan.enabled` es `true`.

## Estado

Implementado y probado: configuración, certificado/pin, ADB/USB, UI y panel, `/api/info`, `/api/state`, `/api/work` (sesiones de OpenCode), `/api/settings` con control de concurrencia, media/volumen/procesos/apps/Control Deck, pairing por QR,LAN TLS, allow-list y SSE.

Pendiente de paridad total: Control Deck completo (~40 tipos), hooks de permisos de IA, integraciones externas (Steam/Discord/OBS/MQTT/Home Assistant), self-update y los ~2.000 tests xUnit restantes.

## Licencia

MIT — igual que el proyecto original.
