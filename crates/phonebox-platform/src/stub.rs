use super::*;

pub(super) async fn system_snapshot() -> SystemSnapshot { SystemSnapshot::default() }
pub(super) async fn processes() -> Vec<ProcessInfo> { Vec::new() }
pub(super) async fn kill_process(_pid: u32) -> bool { false }
pub(super) async fn lock_workstation() -> bool { false }
pub(super) async fn display_off() -> bool { false }
pub(super) async fn sleep_pc() -> bool { false }
pub(super) async fn set_power_plan(_plan: &str) -> bool { false }
pub(super) async fn launch_terminal(_directory: &str, _command: &str) -> bool { false }
pub(super) async fn audio_state() -> AudioState { AudioState::default() }
pub(super) async fn set_volume(_percent: u32) -> bool { false }
pub(super) async fn set_muted(_muted: bool) -> bool { false }
pub(super) async fn focus_process(_pid: u32) -> bool { false }
pub(super) async fn media_state() -> MediaState { MediaState::default() }
pub(super) async fn media_control(_action: MediaAction) -> bool { false }
pub(super) async fn open_spotify() -> bool { false }
pub(super) fn media_art_path() -> Option<std::path::PathBuf> { None }
pub(super) fn start_watchers() {}
pub(super) async fn run_deck_action(_action: DeckAction) -> bool { false }
