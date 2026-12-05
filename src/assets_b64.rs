// assets_b64.rs — binary assets embedded as base64 so the repository stays text-only.
// build.rs decodes these into OUT_DIR/assets at compile time; ui.rs/main.rs/engine.rs
// include them from there (see include_assets! usage).
pub const MINECRAFT_RUS_TTF_B64: &str = concat!(
    "AAEAAAAKAIAAAwAgT1MvMlYw9dgAAAEoAAAAYGNtYXCXZo6kAAAFyAAAAdpnbHlmef/vOAAACcgAAEdMaGVhZPzd7fQAAACsAAAA",
    "NmhoZWEIAwUQAAAA5AAAACRobXR48IADgAAAAYgAAARAbG9jYUqJXHYAAAekAAACJG1heHABHAAoAAABCAAAACBuYW1lPt3hYQAA",
    "URQAAAP8cG9zdABpADMAAFUQAAAAIAABAAAAARma1c5FN18PPPUAAAQAAAAAAMygUaAAAAAAzKk+vQAA/4AEgAOAAAAACAACA",
