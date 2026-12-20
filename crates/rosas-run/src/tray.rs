//! Native OS system tray backend (built on `rune::Tray`) and a headless `MockTray` for tests.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use crate::native::{Counters, Incoming};

const ICON_SIZE: u32 = 32;

/// One item in a tray context menu (mirrors `wire.TrayItemSpec` in Colibri).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TrayItemSpec {
    pub kind: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub checked: bool,
    #[serde(default)]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub items: Vec<TrayItemSpec>,
}

fn default_true() -> bool {
    true
}

/// Payload of the `tray_set` command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TraySetCmd {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub tooltip: Option<String>,
    #[serde(default)]
    pub icon_color: Option<String>,
    #[serde(default)]
    pub icon_png: Option<String>,
    #[serde(default)]
    pub icon_name: Option<String>,
    #[serde(default)]
    pub menu_on_primary_click: bool,
    #[serde(default)]
    pub menu: Vec<TrayItemSpec>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum TrayCmd {
    TraySet(TraySetCmd),
    TrayRemove,
}

/// Headless snapshot of the tray icon and menu state, exposed to tests via `Headless::tray()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MockTray {
    pub active: bool,
    pub id: String,
    pub title: String,
    pub tooltip: String,
    pub icon_name: String,
    pub menu_on_primary_click: bool,
    pub menu: Vec<TrayItemSpec>,
}

impl MockTray {
    /// Returns `true` when an enabled `action` or `check` item with `id` exists anywhere in `menu`.
    pub fn find_enabled_item(&self, id: &str) -> bool {
        find_enabled_in(&self.menu, id)
    }

    fn apply(&mut self, cmd: &TraySetCmd) {
        self.active = true;
        self.id = cmd.id.clone();
        self.title = cmd.title.clone();
        self.tooltip = cmd.tooltip.clone().unwrap_or_default();
        self.icon_name = cmd.icon_name.clone().unwrap_or_default();
        self.menu_on_primary_click = cmd.menu_on_primary_click;
        self.menu = cmd.menu.clone();
    }

    fn clear(&mut self) {
        self.active = false;
        self.menu.clear();
    }
}

fn find_enabled_in(items: &[TrayItemSpec], target: &str) -> bool {
    for it in items {
        match it.kind.as_str() {
            "action" | "check" => {
                if it.enabled && it.id.as_deref() == Some(target) {
                    return true;
                }
            }
            "submenu" if it.enabled && find_enabled_in(&it.items, target) => return true,
            _ => {}
        }
    }
    false
}

/// Parses a `#rgb`, `#rrggbb`, or `#rrggbbaa` color string into sRGB RGBA8.
fn parse_hex_rgba(s: &str) -> Option<[u8; 4]> {
    let hex = s.trim().strip_prefix('#')?;
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 => Some([
            nibble(bytes[0])? * 17,
            nibble(bytes[1])? * 17,
            nibble(bytes[2])? * 17,
            255,
        ]),
        6 => Some([
            nibble(bytes[0])? * 16 + nibble(bytes[1])?,
            nibble(bytes[2])? * 16 + nibble(bytes[3])?,
            nibble(bytes[4])? * 16 + nibble(bytes[5])?,
            255,
        ]),
        8 => Some([
            nibble(bytes[0])? * 16 + nibble(bytes[1])?,
            nibble(bytes[2])? * 16 + nibble(bytes[3])?,
            nibble(bytes[4])? * 16 + nibble(bytes[5])?,
            nibble(bytes[6])? * 16 + nibble(bytes[7])?,
        ]),
        _ => None,
    }
}

/// Builds a `rune::TrayIcon` from a PNG path or a 32×32 antialiased filled circle.
pub fn build_icon(
    icon_color: Option<&str>,
    icon_png: Option<&str>,
) -> Result<rune::TrayIcon, String> {
    if let Some(path) = icon_png.filter(|p| !p.is_empty()) {
        let bytes =
            std::fs::read(path).map_err(|e| format!("could not read tray icon `{path}`: {e}"))?;
        return rune::TrayIcon::from_png(&bytes).map_err(|e| e.to_string());
    }
    let [r, g, b, a] = icon_color
        .filter(|c| !c.is_empty())
        .and_then(parse_hex_rgba)
        .unwrap_or([0x4f, 0x6b, 0xed, 0xff]);
    let mut rgba = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
    let center = (ICON_SIZE as f32 - 1.0) / 2.0;
    let radius = ICON_SIZE as f32 * 0.4;
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            let idx = ((y * ICON_SIZE + x) * 4) as usize;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = (a as f32 * cov).round() as u8;
        }
    }
    Ok(rune::TrayIcon::rgba(ICON_SIZE, ICON_SIZE, rgba))
}

/// Converts wire menu specs into native `rune::TrayItem` values.
pub fn to_rune_items(items: &[TrayItemSpec]) -> Vec<rune::TrayItem> {
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let built = match it.kind.as_str() {
            "action" => {
                let id = it.id.as_deref().unwrap_or("");
                let label = it.label.as_deref().unwrap_or("");
                let mut item = rune::TrayItem::action(id, label).enabled(it.enabled);
                if let Some(sc) = it
                    .shortcut
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .and_then(|s| s.parse::<rune::Shortcut>().ok())
                {
                    item = item.key_equivalent(sc);
                }
                item
            }
            "check" => {
                let id = it.id.as_deref().unwrap_or("");
                let label = it.label.as_deref().unwrap_or("");
                let mut item = rune::TrayItem::check(id, label, it.checked).enabled(it.enabled);
                if let Some(sc) = it
                    .shortcut
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .and_then(|s| s.parse::<rune::Shortcut>().ok())
                {
                    item = item.key_equivalent(sc);
                }
                item
            }
            "submenu" => {
                let label = it.label.as_deref().unwrap_or("");
                rune::TrayItem::submenu(label, to_rune_items(&it.items)).enabled(it.enabled)
            }
            _ => rune::TrayItem::Separator,
        };
        out.push(built);
    }
    out
}

/// Windowed or headless system tray handler owned by `rosas_native`.
pub enum TrayBackend {
    Window {
        tray: Option<rune::Tray>,
        tx: Sender<Incoming>,
        counters: Arc<Counters>,
    },
    Headless(Rc<RefCell<MockTray>>),
}

impl TrayBackend {
    /// Handles a `tray_set` / `tray_remove` JSON command line.
    /// Returns `None` if `line` is not a tray command.
    pub fn dispatch(&mut self, line: &str) -> Option<Result<(), String>> {
        if !line.contains("\"tray_") {
            return None;
        }
        let cmd = match serde_json::from_str::<TrayCmd>(line.trim()) {
            Ok(c) => c,
            Err(_) => return None,
        };
        Some(match (self, cmd) {
            (TrayBackend::Window { tray, tx, counters }, TrayCmd::TraySet(spec_cmd)) => {
                let icon = match build_icon(
                    spec_cmd.icon_color.as_deref(),
                    spec_cmd.icon_png.as_deref(),
                ) {
                    Ok(i) => i,
                    Err(e) => return Some(Err(e)),
                };
                let menu = to_rune_items(&spec_cmd.menu);
                if let Some(existing) = tray.as_ref() {
                    existing.set_title(spec_cmd.title.as_str());
                    existing.set_tooltip(spec_cmd.tooltip.as_deref().unwrap_or(""));
                    if let Some(name) = spec_cmd.icon_name.as_deref() {
                        existing.set_icon_name(name);
                    }
                    if let Err(e) = existing.set_icon(icon) {
                        return Some(Err(e.to_string()));
                    }
                    existing.set_menu(menu);
                    Ok(())
                } else {
                    let mut spec = rune::TraySpec::new(spec_cmd.id, spec_cmd.title, icon)
                        .menu(menu)
                        .menu_on_primary_click(spec_cmd.menu_on_primary_click);
                    if let Some(tip) = spec_cmd.tooltip {
                        spec = spec.tooltip(tip);
                    }
                    if let Some(name) = spec_cmd.icon_name {
                        spec = spec.icon_name(name);
                    }
                    let ev_tx = tx.clone();
                    let ev_counters = Arc::clone(counters);
                    match rune::Tray::new(spec, move |ev| {
                        ev_counters.incoming.fetch_add(1, Ordering::SeqCst);
                        let _ = ev_tx.send(Incoming::Tray(ev));
                    }) {
                        Ok(created) => {
                            *tray = Some(created);
                            Ok(())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
            }
            (TrayBackend::Window { tray, .. }, TrayCmd::TrayRemove) => {
                *tray = None;
                Ok(())
            }
            (TrayBackend::Headless(mock), TrayCmd::TraySet(spec_cmd)) => {
                if let Err(e) =
                    build_icon(spec_cmd.icon_color.as_deref(), spec_cmd.icon_png.as_deref())
                {
                    return Some(Err(e));
                }
                mock.borrow_mut().apply(&spec_cmd);
                Ok(())
            }
            (TrayBackend::Headless(mock), TrayCmd::TrayRemove) => {
                mock.borrow_mut().clear();
                Ok(())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tray_commands_and_ignores_others() {
        let mock = Rc::new(RefCell::new(MockTray::default()));
        let mut backend = TrayBackend::Headless(Rc::clone(&mock));
        assert!(backend.dispatch(r#"{"cmd":"blur"}"#).is_none());

        let set_line = r##"{"cmd":"tray_set","id":"dev.rosas.test","title":"Rosa's","tooltip":"Ready","icon_color":"#e11d48","menu":[{"kind":"action","id":"open","label":"Open","shortcut":"ctrl+o"},{"kind":"submenu","label":"More","items":[{"kind":"check","id":"pin","label":"Pin","checked":true},{"kind":"action","id":"off","label":"Off","enabled":false}]},{"kind":"sep"}]}"##;
        backend.dispatch(set_line).unwrap().unwrap();
        let state = mock.borrow();
        assert!(state.active);
        assert_eq!(state.id, "dev.rosas.test");
        assert_eq!(state.title, "Rosa's");
        assert_eq!(state.tooltip, "Ready");
        assert!(state.find_enabled_item("open"));
        assert!(state.find_enabled_item("pin"));
        assert!(!state.find_enabled_item("off"));
        assert!(!state.find_enabled_item("missing"));
        drop(state);

        backend
            .dispatch(r#"{"cmd":"tray_remove"}"#)
            .unwrap()
            .unwrap();
        assert!(!mock.borrow().active);
    }

    #[test]
    fn builds_default_and_hex_icons() {
        assert!(build_icon(None, None).is_ok());
        assert!(build_icon(Some("#09f"), None).is_ok());
        assert_eq!(parse_hex_rgba("#ff0088"), Some([255, 0, 136, 255]));
        assert_eq!(parse_hex_rgba("#ff008880"), Some([255, 0, 136, 128]));
        assert_eq!(parse_hex_rgba("bad"), None);
    }

    #[test]
    fn converts_nested_items_and_shortcuts() {
        let specs = vec![
            TrayItemSpec {
                kind: "action".into(),
                id: Some("quit".into()),
                label: Some("Quit".into()),
                enabled: true,
                shortcut: Some("mod+q".into()),
                ..TrayItemSpec::default()
            },
            TrayItemSpec {
                kind: "submenu".into(),
                label: Some("Recent".into()),
                enabled: true,
                items: vec![TrayItemSpec {
                    kind: "check".into(),
                    id: Some("dark".into()),
                    label: Some("Dark".into()),
                    enabled: true,
                    checked: true,
                    ..TrayItemSpec::default()
                }],
                ..TrayItemSpec::default()
            },
            TrayItemSpec {
                kind: "sep".into(),
                ..TrayItemSpec::default()
            },
        ];
        let items = to_rune_items(&specs);
        assert_eq!(items.len(), 3);
        assert!(items[0].key_equivalent_shortcut().is_some());
        assert!(matches!(items[1], rune::TrayItem::Submenu { .. }));
        assert!(matches!(items[2], rune::TrayItem::Separator));
    }

    #[test]
    fn missing_png_path_returns_error() {
        let err = build_icon(None, Some("nonexistent-rosas-tray-icon.png")).unwrap_err();
        assert!(err.contains("could not read tray icon"));
    }
}
