//! The OpenSubsonic response envelope in XML, JSON and JSONP.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

pub const API_VERSION: &str = "1.16.1";
pub const SERVER_TYPE: &str = "Lumen";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Xml,
    Json,
    /// JSONP with an already validated callback name.
    Jsonp,
}

/// An OpenSubsonic error code with its standard message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ApiError {
    pub code: u32,
    pub message: String,
}

impl ApiError {
    pub fn new(code: u32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn missing_parameter(name: &str) -> Self {
        Self::new(10, format!("Required parameter is missing: {name}"))
    }
    pub fn wrong_credentials() -> Self {
        Self::new(40, "Wrong username or password")
    }
    pub fn token_auth_unsupported() -> Self {
        Self::new(41, "Token authentication not supported")
    }
    pub fn unauthorized() -> Self {
        Self::new(50, "User is not authorized for the given operation")
    }
    pub fn not_found() -> Self {
        Self::new(70, "The requested data was not found")
    }
}

/// How one request wants its answer written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Render {
    pub format: Format,
    pub callback: Option<String>,
}

impl Render {
    pub const JSON: Render = Render {
        format: Format::Json,
        callback: None,
    };

    /// Reads `f` and `callback`. An unknown `f` falls back to XML, as Subsonic
    /// does; JSONP without a safe callback is an error.
    pub fn from_params(f: Option<&str>, callback: Option<&str>) -> Result<Self, ApiError> {
        match f {
            Some("json") => Ok(Self::JSON),
            Some("jsonp") => match callback {
                None => Err(ApiError::missing_parameter("callback")),
                Some(name) if valid_callback(name) => Ok(Render {
                    format: Format::Jsonp,
                    callback: Some(name.to_owned()),
                }),
                Some(_) => Err(ApiError::new(10, "Invalid callback")),
            },
            _ => Ok(Render {
                format: Format::Xml,
                callback: None,
            }),
        }
    }
}

/// A plain JavaScript identifier: nothing a script could be smuggled through.
pub fn valid_callback(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 64
        && (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn base(status: &str) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("status".into(), json!(status));
    map.insert("version".into(), json!(API_VERSION));
    map.insert("type".into(), json!(SERVER_TYPE));
    map.insert("serverVersion".into(), json!(SERVER_VERSION));
    map.insert("openSubsonic".into(), json!(true));
    map
}

/// The `subsonic-response` object. `payload` keys are merged into it.
pub fn ok_envelope(payload: Value) -> Value {
    let mut map = base("ok");
    if let Value::Object(extra) = payload {
        map.extend(extra);
    }
    Value::Object(map)
}

pub fn error_envelope(err: &ApiError) -> Value {
    let mut map = base("failed");
    map.insert(
        "error".into(),
        json!({ "code": err.code, "message": err.message }),
    );
    Value::Object(map)
}

/// Renders an envelope. Subsonic answers 200 even for errors.
pub fn render(render: &Render, envelope: Value) -> Response {
    let (content_type, body) = match render.format {
        Format::Json => (
            "application/json; charset=utf-8",
            json!({ "subsonic-response": envelope }).to_string(),
        ),
        Format::Jsonp => (
            "text/javascript; charset=utf-8",
            format!(
                "{}({})",
                render.callback.as_deref().unwrap_or("callback"),
                json!({ "subsonic-response": envelope })
            ),
        ),
        Format::Xml => ("text/xml; charset=utf-8", to_xml(&envelope)),
    };
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub fn render_ok(r: &Render, payload: Value) -> Response {
    render(r, ok_envelope(payload))
}

pub fn render_error(r: &Render, err: &ApiError) -> Response {
    render(r, error_envelope(err))
}

fn to_xml(envelope: &Value) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    let mut root = envelope.clone();
    if let Value::Object(map) = &mut root {
        // Subsonic declares its namespace on the root only.
        map.insert("xmlns".into(), json!("http://subsonic.org/restapi"));
    }
    write_element("subsonic-response", &root, &mut out);
    out
}

fn write_element(name: &str, value: &Value, out: &mut String) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| write_element(name, item, out)),
        Value::Object(map) => {
            out.push('<');
            out.push_str(name);
            let mut children = Vec::new();
            for (key, val) in map {
                match val {
                    Value::Object(_) | Value::Array(_) => children.push((key, val)),
                    Value::Null => {}
                    scalar => {
                        out.push(' ');
                        out.push_str(key);
                        out.push_str("=\"");
                        escape(&scalar_text(scalar), out);
                        out.push('"');
                    }
                }
            }
            if children.is_empty() {
                out.push_str("/>");
            } else {
                out.push('>');
                for (key, val) in children {
                    write_element(key, val, out);
                }
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
        }
        Value::Null => {}
        scalar => {
            out.push('<');
            out.push_str(name);
            out.push('>');
            escape(&scalar_text(scalar), out);
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
    }
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Control characters other than tab, CR and LF are illegal in XML 1.0.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_accepts_identifiers_only() {
        assert!(valid_callback("cb"));
        assert!(valid_callback("_cb$1"));
        for bad in [
            "",
            "1cb",
            "a.b",
            "a b",
            "alert(1)//",
            "<script>",
            "a;b",
            &"x".repeat(65),
        ] {
            assert!(!valid_callback(bad), "{bad}");
        }
    }

    #[test]
    fn render_params() {
        assert_eq!(Render::from_params(None, None).unwrap().format, Format::Xml);
        assert_eq!(
            Render::from_params(Some("json"), None).unwrap().format,
            Format::Json
        );
        assert_eq!(
            Render::from_params(Some("jsonp"), None).unwrap_err().code,
            10
        );
        assert_eq!(
            Render::from_params(Some("jsonp"), Some("a(1)"))
                .unwrap_err()
                .code,
            10
        );
        assert_eq!(
            Render::from_params(Some("jsonp"), Some("cb"))
                .unwrap()
                .callback
                .as_deref(),
            Some("cb")
        );
    }

    #[test]
    fn xml_escapes_and_nests() {
        let env = ok_envelope(json!({
            "thing": { "name": "a<b>&\"'", "list": [1, 2] }
        }));
        let xml = to_xml(&env);
        assert!(xml.starts_with("<?xml"));
        assert!(xml.contains("xmlns=\"http://subsonic.org/restapi\""));
        assert!(xml.contains("name=\"a&lt;b&gt;&amp;&quot;&apos;\""));
        assert!(xml.contains("<list>1</list><list>2</list>"));
        assert!(xml.ends_with("</subsonic-response>"));
    }

    #[test]
    fn error_envelope_shape() {
        let env = error_envelope(&ApiError::wrong_credentials());
        assert_eq!(env["status"], "failed");
        assert_eq!(env["error"]["code"], 40);
        let xml = to_xml(&env);
        assert!(xml.contains("<error code=\"40\""));
    }
}
