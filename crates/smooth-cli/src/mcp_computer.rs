//! This Mac's apps as MCP tools (SMOODEV-4323), thin over `crate::computer`.

use rmcp::{handler::server::wrapper::Parameters, model::ErrorData, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::computer;
use crate::mcp_chrome::blocking;
use crate::mcp_serve::SmoothMcp;

const fn yes() -> bool {
    true
}

const fn one() -> u32 {
    1
}

const fn page() -> f64 {
    1.0
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppArgs {
    /// The app's name ("Notes") or bundle id.
    pub app: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SnapshotArgs {
    /// The app's name ("Notes") or bundle id.
    pub app: String,
    /// Only what contains this text, with what it is in. For large windows.
    #[serde(default)]
    pub find: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClickArgs {
    pub app: String,
    /// The element's ref from the latest `computer_snapshot`, like a12.
    #[serde(default)]
    pub r#ref: Option<String>,
    /// A point in the picture from `computer_screenshot`, instead of ref.
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    /// 2 for a double click.
    #[serde(default = "one")]
    pub count: u32,
    /// A right click.
    #[serde(default)]
    pub right: bool,
    /// Return a fresh snapshot with the result (default true).
    #[serde(default = "yes")]
    pub snapshot: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeArgs {
    pub app: String,
    pub text: String,
    /// The field's ref. Without it, the text goes where the app's cursor is.
    #[serde(default)]
    pub r#ref: Option<String>,
    /// Add to the field instead of replacing what is in it.
    #[serde(default)]
    pub add: bool,
    /// Return a fresh snapshot with the result (default true).
    #[serde(default = "yes")]
    pub snapshot: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyArgs {
    pub app: String,
    /// Return, Escape, Tab, Down, cmd+shift+s.
    pub key: String,
    /// Return a fresh snapshot with the result (default true).
    #[serde(default = "yes")]
    pub snapshot: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScrollArgs {
    pub app: String,
    /// How far, in pages; negative goes up (default 1).
    #[serde(default = "page")]
    pub pages: f64,
    /// Scroll the list or area this ref is in. Without it, the window.
    #[serde(default)]
    pub r#ref: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MenuArgs {
    pub app: String,
    /// Titles from the menu bar down, like File then Export as PDF. A menu alone lists what is in it.
    pub path: Vec<String>,
}

#[tool_router(router = computer_tool_router, vis = "pub(crate)")]
impl SmoothMcp {
    #[tool(
        name = "computer_apps",
        description = "The Mac apps that are open and which of them agents may use. The user is asked the first time you use an app.",
        annotations(read_only_hint = true)
    )]
    pub async fn computer_apps(&self) -> Result<String, ErrorData> {
        blocking(|| computer::ask("apps", &json!({}))).await
    }

    #[tool(
        name = "computer_open",
        description = "Start a Mac app in the background: it doesn't come to the front."
    )]
    pub async fn computer_open(&self, params: Parameters<AppArgs>) -> Result<String, ErrorData> {
        blocking(move || computer::ask("open", &json!({"app": params.0.app}))).await
    }

    #[tool(
        name = "computer_snapshot",
        description = "Read a Mac app's windows as text: buttons, fields, rows and their values, with a ref for each one you can act on. Start here, not with a picture.",
        annotations(read_only_hint = true)
    )]
    pub async fn computer_snapshot(&self, params: Parameters<SnapshotArgs>) -> Result<String, ErrorData> {
        blocking(move || computer::ask("snapshot", &json!({"app": params.0.app, "find": params.0.find}))).await
    }

    #[tool(
        name = "computer_click",
        description = "Click in a Mac app by ref, without moving the user's pointer or bringing the app to the front. x/y from computer_screenshot is the fallback for what has no ref. Returns a fresh snapshot: check that it did what you wanted."
    )]
    pub async fn computer_click(&self, params: Parameters<ClickArgs>) -> Result<String, ErrorData> {
        let a = params.0;
        let args = json!({"app": a.app, "ref": a.r#ref, "x": a.x, "y": a.y, "count": a.count, "right": a.right});
        blocking(move || computer::act("click", &args, a.snapshot)).await
    }

    #[tool(
        name = "computer_type",
        description = "Fill a field in a Mac app by ref (replaces what is in it; add=true adds), or type where its cursor is. Never passwords."
    )]
    pub async fn computer_type(&self, params: Parameters<TypeArgs>) -> Result<String, ErrorData> {
        let a = params.0;
        let args = json!({"app": a.app, "ref": a.r#ref, "text": a.text, "add": a.add});
        blocking(move || computer::act("type", &args, a.snapshot)).await
    }

    #[tool(
        name = "computer_key",
        description = "Press a key or shortcut in a Mac app: Return, Escape, Down, cmd+s. For a command in the menu bar, computer_menu is more reliable."
    )]
    pub async fn computer_key(&self, params: Parameters<KeyArgs>) -> Result<String, ErrorData> {
        let a = params.0;
        let args = json!({"app": a.app, "key": a.key});
        blocking(move || computer::act("key", &args, a.snapshot)).await
    }

    #[tool(
        name = "computer_scroll",
        description = "Scroll a Mac app's window, or the list a ref is in, and return a fresh snapshot."
    )]
    pub async fn computer_scroll(&self, params: Parameters<ScrollArgs>) -> Result<String, ErrorData> {
        let args = json!({"app": params.0.app, "pages": params.0.pages, "ref": params.0.r#ref});
        blocking(move || computer::act("scroll", &args, true)).await
    }

    #[tool(
        name = "computer_menu",
        description = "Choose from a Mac app's menu bar by title, or list a menu's items by naming only the menu."
    )]
    pub async fn computer_menu(&self, params: Parameters<MenuArgs>) -> Result<String, ErrorData> {
        blocking(move || computer::ask("menu", &json!({"app": params.0.app, "path": params.0.path}))).await
    }

    #[tool(
        name = "computer_screenshot",
        description = "A picture of a Mac app's window, saved as a file for you to read. Only for what computer_snapshot can't show, such as a drawing or a map.",
        annotations(read_only_hint = true)
    )]
    pub async fn computer_screenshot(&self, params: Parameters<AppArgs>) -> Result<String, ErrorData> {
        blocking(move || computer::ask("screenshot", &json!({"app": params.0.app}))).await
    }
}
