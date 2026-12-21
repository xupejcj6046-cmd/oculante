use log::{debug, error, info, warn};
use std::collections::{BTreeMap, BTreeSet};

use crate::appstate::OculanteState;
use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Hash, Clone, Serialize, Deserialize, PartialOrd, Ord)]
pub enum InputEvent {
    AlwaysOnTop,
    Fullscreen,
    InfoMode,
    EditMode,
    NextImage,
    FirstImage,
    LastImage,
    PreviousImage,
    RedChannel,
    GreenChannel,
    BlueChannel,
    AlphaChannel,
    RGBChannel,
    RGBAChannel,
    ResetView,
    ZoomOut,
    ZoomIn,
    ZoomActualSize,
    ZoomDouble,
    ZoomThree,
    ZoomFour,
    ZoomFive,
    CompareNext,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    DeleteFile,
    ClearImage,
    LosslessRotateRight,
    LosslessRotateLeft,
    Copy,
    Paste,
    Browse,
    Quit,
    ZenMode,
    ScrubBar,
    CopyPath,
    /// The next image of a file that holds several
    NextItem,
    PreviousItem,
    /// 動圖從第一格重播
    ReplayAnimation,
    /// 動圖播完要不要從頭再播
    RepeatAnimation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Shortcut {
    pub keys: BTreeSet<Key>,
    pub modifiers: Modifiers,
}

impl Shortcut {
    fn key(k: Key) -> Self {
        Self {
            keys: BTreeSet::from([k]),
            modifiers: Modifiers::NONE,
        }
    }

    fn ctrl_key(k: Key) -> Self {
        #[cfg(not(target_os = "macos"))]
        let modifiers = Modifiers::CTRL;
        #[cfg(target_os = "macos")]
        let modifiers = Modifiers::MAC_CMD;
        Self {
            keys: BTreeSet::from([k]),
            modifiers,
        }
    }

    fn ctrl_shift_key(k: Key) -> Self {
        #[cfg(not(target_os = "macos"))]
        let modifiers = Modifiers::CTRL;
        #[cfg(target_os = "macos")]
        let modifiers = Modifiers::MAC_CMD;
        Self {
            keys: BTreeSet::from([k]),
            modifiers: Modifiers {
                shift: true,
                ..modifiers
            },
        }
    }

    fn shift_key(k: Key) -> Self {
        Self {
            keys: BTreeSet::from([k]),
            modifiers: Modifiers::SHIFT,
        }
    }

    /// Human-readable display string
    pub fn to_string_pretty(&self) -> String {
        let mut parts = Vec::new();
        // "command" is the cmd key on macOS and ctrl everywhere else
        let command_is_ctrl = !cfg!(target_os = "macos");
        if self.modifiers.ctrl || (self.modifiers.command && command_is_ctrl) {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers.mac_cmd || (self.modifiers.command && !command_is_ctrl) {
            parts.push("Cmd".to_string());
        }
        if self.modifiers.alt {
            parts.push("Alt".to_string());
        }
        if self.modifiers.shift {
            parts.push("Shift".to_string());
        }
        for k in &self.keys {
            parts.push(match *k {
                Key::ArrowLeft => "←",
                Key::ArrowRight => "→",
                Key::ArrowUp => "↑",
                Key::ArrowDown => "↓",
                Key::Minus => "−",
                Key::Space => "空白鍵",
                Key::Escape => "Esc",
                _ => k.symbol_or_name(),
            }.to_owned());
        }
        parts.join(" + ")
    }
}

pub type Shortcuts = BTreeMap<InputEvent, Shortcut>;

/// Shift, Ctrl, Alt and the Super key. Since egui 0.36 they are keys of their own as
/// well, a shortcut has them only as modifiers: with them among its keys it never fires.
pub fn is_modifier_key(key: &Key) -> bool {
    use Key::*;
    matches!(
        key,
        ShiftLeft
            | ShiftRight
            | ControlLeft
            | ControlRight
            | AltLeft
            | AltRight
            | SuperLeft
            | SuperRight
    )
}

/// Reads the shortcuts as they are saved now, and as 0.9.6 and older saved
/// them: a list of key names with the modifiers among them, like
/// ["LShift", "Right"]. Those could not be read, and with them nothing of the
/// settings. A shortcut that can not be read keeps its default. Modifiers saved among
/// the keys, as the 1.0 release candidates assigned them, are dropped from the keys.
pub fn deserialize_shortcuts<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Shortcuts, D::Error> {
    let saved = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    let mut shortcuts = Shortcuts::new();
    for (event, value) in saved {
        let Ok(event) = serde_json::from_value::<InputEvent>(serde_json::Value::String(event))
        else {
            continue;
        };
        let shortcut = serde_json::from_value::<Shortcut>(value.clone())
            .ok()
            .or_else(|| {
                shortcut_from_key_names(&serde_json::from_value::<Vec<String>>(value).ok()?)
            })
            .map(|mut shortcut| {
                shortcut.keys.retain(|key| !is_modifier_key(key));
                shortcut
            })
            .filter(|shortcut| !shortcut.keys.is_empty());
        if let Some(shortcut) = shortcut {
            shortcuts.insert(event, shortcut);
        }
    }
    Ok(shortcuts)
}

/// A shortcut from key names as the notan versions saved them
fn shortcut_from_key_names(names: &[String]) -> Option<Shortcut> {
    let mut keys = BTreeSet::new();
    let mut modifiers = Modifiers::NONE;
    for name in names {
        match name.as_str() {
            "LShift" | "RShift" => modifiers.shift = true,
            "LAlt" | "RAlt" => modifiers.alt = true,
            // as in the default shortcuts: cmd on macOS, ctrl elsewhere
            "LControl" | "RControl" => {
                modifiers |= if cfg!(target_os = "macos") {
                    Modifiers::MAC_CMD
                } else {
                    Modifiers::CTRL
                }
            }
            other => {
                let key = match other {
                    "LBracket" => "[",
                    "RBracket" => "]",
                    "Back" => "Backspace",
                    // Key0 to Key9
                    digit if digit.len() == 4 && digit.starts_with("Key") => &digit[3..],
                    key => key,
                };
                keys.insert(Key::from_name(key)?);
            }
        }
    }
    (!keys.is_empty()).then_some(Shortcut { keys, modifiers })
}

pub fn default_shortcuts() -> Shortcuts {
    use Key::*;
    let mut s = Shortcuts::new();
    s.insert(InputEvent::AlwaysOnTop, Shortcut::key(T));
    s.insert(InputEvent::Fullscreen, Shortcut::key(F));
    s.insert(InputEvent::ResetView, Shortcut::key(V));
    s.insert(InputEvent::Quit, Shortcut::key(Q));
    s.insert(InputEvent::InfoMode, Shortcut::key(I));
    s.insert(InputEvent::EditMode, Shortcut::key(E));
    s.insert(InputEvent::RedChannel, Shortcut::key(R));
    s.insert(InputEvent::GreenChannel, Shortcut::key(G));
    s.insert(InputEvent::BlueChannel, Shortcut::key(B));
    s.insert(InputEvent::AlphaChannel, Shortcut::key(A));
    s.insert(InputEvent::RGBChannel, Shortcut::key(U));
    s.insert(InputEvent::RGBAChannel, Shortcut::key(C));
    s.insert(InputEvent::CompareNext, Shortcut::shift_key(C));
    s.insert(InputEvent::PreviousImage, Shortcut::key(ArrowLeft));
    s.insert(InputEvent::FirstImage, Shortcut::key(Home));
    s.insert(InputEvent::LastImage, Shortcut::key(End));
    s.insert(InputEvent::NextImage, Shortcut::key(ArrowRight));
    s.insert(InputEvent::NextItem, Shortcut::key(ArrowDown));
    s.insert(InputEvent::PreviousItem, Shortcut::key(ArrowUp));
    s.insert(InputEvent::ZoomIn, Shortcut::key(Equals));
    s.insert(InputEvent::ZoomOut, Shortcut::key(Minus));
    s.insert(InputEvent::ZoomActualSize, Shortcut::key(Num1));
    s.insert(InputEvent::ZoomDouble, Shortcut::key(Num2));
    s.insert(InputEvent::ZoomThree, Shortcut::key(Num3));
    s.insert(InputEvent::ZoomFour, Shortcut::key(Num4));
    s.insert(InputEvent::ZoomFive, Shortcut::key(Num5));
    s.insert(InputEvent::LosslessRotateLeft, Shortcut::key(OpenBracket));
    s.insert(InputEvent::LosslessRotateRight, Shortcut::key(CloseBracket));
    s.insert(InputEvent::ZenMode, Shortcut::key(Z));
    s.insert(InputEvent::ScrubBar, Shortcut::key(S));
    s.insert(InputEvent::DeleteFile, Shortcut::key(Delete));
    s.insert(InputEvent::ClearImage, Shortcut::shift_key(Delete));
    s.insert(InputEvent::Browse, Shortcut::ctrl_key(O));
    s.insert(InputEvent::PanRight, Shortcut::shift_key(ArrowRight));
    s.insert(InputEvent::PanLeft, Shortcut::shift_key(ArrowLeft));
    s.insert(InputEvent::PanDown, Shortcut::shift_key(ArrowDown));
    s.insert(InputEvent::PanUp, Shortcut::shift_key(ArrowUp));
    s.insert(InputEvent::Paste, Shortcut::ctrl_key(V));
    s.insert(InputEvent::Copy, Shortcut::ctrl_key(C));
    s.insert(InputEvent::CopyPath, Shortcut::ctrl_shift_key(C));
    // MPV 用 Home 回開頭、大寫 L 切換重複；這裡 Home 已經是第一張圖，重播改用 Shift + Home
    s.insert(InputEvent::ReplayAnimation, Shortcut::shift_key(Home));
    s.insert(InputEvent::RepeatAnimation, Shortcut::shift_key(L));
    s
}

/// 設定檔沒有的動作（例如舊設定檔沒有後來加的動作）補上預設鍵。
/// 那組鍵已經被別的動作用掉就不補，不搶使用者自己設的鍵。
pub fn add_missing_defaults(shortcuts: &mut Shortcuts) {
    for (event, shortcut) in default_shortcuts() {
        if !shortcuts.contains_key(&event) && !shortcuts.values().any(|s| *s == shortcut) {
            shortcuts.insert(event, shortcut);
        }
    }
}

/// Check if a shortcut's command is currently triggered, reading from egui input.
/// Whether egui turns pressing this key with these modifiers into a clipboard
/// event. It does not pass such a key press on: copy and cut arrive as
/// `Event::Copy` and `Event::Cut`, a paste only as `Event::Paste` if the clipboard
/// holds text. The key release is passed on as usual.
fn clipboard_event(key: Key, modifiers: Modifiers) -> bool {
    (modifiers.command || modifiers.ctrl || modifiers.mac_cmd)
        && matches!(key, Key::C | Key::X | Key::V)
}

pub fn key_pressed(ctx: &egui::Context, state: &mut OculanteState, command: InputEvent) -> bool {
    if state.key_grab {
        return false;
    }

    let shortcut = match state.persistent_settings.shortcuts.get(&command) {
        Some(s) => s,
        None => {
            let shortcuts = &mut state.persistent_settings.shortcuts;
            if let Some(default) = default_shortcuts().get(&command) {
                // 預設鍵被別的動作用掉時不補，免得一按兩個動作一起做
                if !shortcuts.values().any(|s| s == default) {
                    warn!("Command not registered: '{:?}'", command);
                    info!("Inserted default shortcut for: {:?}", command);
                    shortcuts.insert(command, default.clone());
                }
            } else {
                error!(
                    "No default shortcut for {:?}. Please report this as a bug.",
                    command
                );
            }
            return false;
        }
    };

    let shortcut = shortcut.clone();

    ctx.input(|input| {
        let is_release = command == InputEvent::Fullscreen;

        for key in &shortcut.keys {
            let matched = input.events.iter().any(|event| match event {
                egui::Event::Key {
                    key: k,
                    pressed,
                    modifiers,
                    ..
                } => {
                    // Pasting only shows up when the key is released, see `clipboard_event`
                    let on_release =
                        is_release || (*key == Key::V && clipboard_event(*key, shortcut.modifiers));
                    // `matches_exact` knows that ctrl is the command key outside of macOS
                    k == key
                        && *pressed != on_release
                        && modifiers.matches_exact(shortcut.modifiers)
                }
                egui::Event::Copy => {
                    *key == Key::C
                        && clipboard_event(*key, shortcut.modifiers)
                        && input.modifiers.matches_exact(shortcut.modifiers)
                }
                egui::Event::Cut => {
                    *key == Key::X
                        && clipboard_event(*key, shortcut.modifiers)
                        && input.modifiers.matches_exact(shortcut.modifiers)
                }
                _ => false,
            });
            if !matched {
                return false;
            }
        }

        debug!("Matched shortcut {:?}", command);
        true
    })
}

pub fn lookup(shortcuts: &Shortcuts, command: &InputEvent) -> String {
    if let Some(shortcut) = shortcuts.get(command) {
        return shortcut.to_string_pretty();
    }
    "None".into()
}

#[test]
fn shortcut_labels_use_the_keycaps() {
    use Key::*;
    for (key, label) in [
        (ArrowLeft, "←"), (ArrowRight, "→"), (ArrowUp, "↑"), (ArrowDown, "↓"),
        (Minus, "−"), (Equals, "="), (Num1, "1"), (Space, "空白鍵"),
        (OpenBracket, "["), (CloseBracket, "]"),
    ] {
        assert_eq!(Shortcut::key(key).to_string_pretty(), label);
    }
    assert_eq!(Shortcut::shift_key(ArrowLeft).to_string_pretty(), "Shift + ←");
}

/// 重播、重複播的鍵不跟其他預設鍵重複，也不會因為沒按 Shift 就觸發換圖
#[test]
fn animation_keys_do_not_clash() {
    let defaults = default_shortcuts();
    let replay = &defaults[&InputEvent::ReplayAnimation];
    let repeat = &defaults[&InputEvent::RepeatAnimation];
    assert_eq!(replay.to_string_pretty(), "Shift + Home");
    assert_eq!(repeat.to_string_pretty(), "Shift + L");
    for (event, shortcut) in &defaults {
        if !matches!(event, InputEvent::ReplayAnimation | InputEvent::RepeatAnimation) {
            assert_ne!(shortcut, replay, "{event:?}");
            assert_ne!(shortcut, repeat, "{event:?}");
        }
    }
    // Home 單按還是第一張圖
    assert_eq!(defaults[&InputEvent::FirstImage], Shortcut::key(Key::Home));
}

/// 舊設定檔沒有新動作就補預設鍵；使用者已經把那組鍵給別的動作就不補
#[test]
fn old_settings_get_the_new_keys_unless_taken() {
    let mut old = default_shortcuts();
    old.remove(&InputEvent::ReplayAnimation);
    old.remove(&InputEvent::RepeatAnimation);
    let mut filled = old.clone();
    add_missing_defaults(&mut filled);
    assert_eq!(filled, default_shortcuts());

    // 使用者把 Shift + L 設給「離開」
    let mut taken = old;
    taken.insert(InputEvent::Quit, Shortcut::shift_key(Key::L));
    add_missing_defaults(&mut taken);
    assert!(!taken.contains_key(&InputEvent::RepeatAnimation));
    assert_eq!(taken[&InputEvent::Quit], Shortcut::shift_key(Key::L));
    assert!(taken.contains_key(&InputEvent::ReplayAnimation));
    // 按下時也不會把被占用的鍵補回去
    let ctx = egui::Context::default();
    let mut state = OculanteState::default();
    state.persistent_settings.shortcuts = taken;
    let press = egui::RawInput {
        events: vec![egui::Event::Key {
            key: Key::L,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(press, |ui| {
        assert!(!key_pressed(ui.ctx(), &mut state, InputEvent::RepeatAnimation));
        assert!(key_pressed(ui.ctx(), &mut state, InputEvent::Quit));
    });
    output.textures_delta.clear();
    assert!(!state.persistent_settings.shortcuts.contains_key(&InputEvent::RepeatAnimation));
}
