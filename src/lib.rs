#![cfg(any(test, target_arch = "wasm32"))]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

mod parser;

type Result<T> = std::result::Result<T, String>;

const PAGE_SIZE: usize = 100;
const MAX_PAGES_PER_TAG: usize = 5;
const MAX_TAGS: usize = 80;
const MAX_REMOTE_MESSAGES: usize = 4000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteTag {
    name: String,
    remote_id: String,
    color: String,
    group_name: String,
    group_position: i64,
    is_system: bool,
    is_hidden: bool,
    position: i64,
}

#[derive(Clone, Debug)]
struct RemoteMessage {
    mid: String,
    message_id: String,
    subject: String,
    from: String,
    sent_date: String,
    size: Option<i64>,
    tags: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageTags {
    message_id: String,
    subject: String,
    sender: String,
    date: String,
    size: Option<i64>,
    tag_ids: BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncResult {
    tags: Vec<RemoteTag>,
    messages: Vec<MessageTags>,
    truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApiStyle {
    CoreMailJson,
    Js6Json,
    Js6Form,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    path: &'a str,
    method: &'a str,
    query: BTreeMap<String, String>,
    json: Option<&'a Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    status: u16,
    content_type: String,
    body: String,
}

struct Api<'a> {
    style: ApiStyle,
    request: &'a dyn Fn(Request<'_>) -> Result<Response>,
}

impl Api<'_> {
    fn request(&self, path: &str, func: &str, body: &Value, form: bool) -> Result<Value> {
        let mut query = BTreeMap::from([("func".to_owned(), func.to_owned())]);
        if form {
            if let Some(object) = body.as_object() {
                query.extend(object.iter().map(|(key, value)| {
                    let value = value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string());
                    (key.clone(), value)
                }));
            }
        }
        let response = (self.request)(Request {
            path,
            method: if form { "GET" } else { "POST" },
            query,
            json: (!form).then_some(body),
        })?;
        parser::read_reply(response.status, &response.content_type, &response.body)
    }

    fn call_with(&self, style: ApiStyle, func: &str, body: &Value) -> Result<Value> {
        let path = match style {
            ApiStyle::CoreMailJson => "/coremail/s/json",
            ApiStyle::Js6Json => "/js6/s/json",
            ApiStyle::Js6Form => "/js6/s",
        };
        self.request(path, func, body, style == ApiStyle::Js6Form)
    }

    fn call_json_post(&self, func: &str, body: &Value) -> Result<Value> {
        self.request(
            if self.style == ApiStyle::CoreMailJson {
                "/coremail/s/json"
            } else {
                "/js6/s"
            },
            func,
            body,
            false,
        )
    }

    fn call(&self, func: &str, body: &Value) -> Result<Value> {
        let styles = if self.style == ApiStyle::CoreMailJson {
            [ApiStyle::CoreMailJson, ApiStyle::Js6Json, ApiStyle::Js6Form]
        } else {
            [ApiStyle::Js6Form, ApiStyle::Js6Json, ApiStyle::CoreMailJson]
        };
        let mut last = "网易网页接口不可用".to_owned();
        for style in styles {
            match self.call_with(style, func, body) {
                Ok(value) => return Ok(value),
                Err(error) if error.contains("会话") || error.contains("登录") => {
                    return Err(error)
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }
}

fn sync(api: &Api<'_>) -> Result<SyncResult> {
    let mut tags = parser::list_tags(api)?;
    let mut truncated = tags.len() > MAX_TAGS;
    tags.truncate(MAX_TAGS);
    let mut messages = BTreeMap::<String, MessageTags>::new();
    let mut fetched = 0;
    'tags: for tag in &tags {
        let mut start = 0;
        for _ in 0..MAX_PAGES_PER_TAG {
            let (page, total) = parser::list_messages(api, &tag.remote_id, &tag.remote_id, start)?;
            let count = page.len();
            for message in page {
                if fetched >= MAX_REMOTE_MESSAGES {
                    truncated = true;
                    break 'tags;
                }
                fetched += 1;
                let entry = messages.entry(message.mid).or_insert_with(|| MessageTags {
                    message_id: message.message_id,
                    subject: message.subject,
                    sender: message.from,
                    date: message.sent_date,
                    size: message.size,
                    tag_ids: BTreeSet::new(),
                });
                entry.tag_ids.extend(message.tags.into_iter().filter(|id| {
                    !id.trim().is_empty() && !id.to_ascii_lowercase().starts_with("%st_")
                }));
            }
            start += count;
            if count < PAGE_SIZE || (total > 0 && start >= total) {
                break;
            }
        }
    }
    Ok(SyncResult {
        tags,
        messages: messages.into_values().collect(),
        truncated,
    })
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;

    #[link(wasm_import_module = "anser")]
    extern "C" {
        fn request(ptr: u32, len: u32) -> i32;
        fn read_response(ptr: u32, capacity: u32) -> i32;
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        action: String,
        session_path: String,
    }

    fn network(command: Request<'_>) -> Result<Response> {
        let input = serde_json::to_vec(&command).map_err(|_| "无法编码网易标签请求")?;
        let size = unsafe { request(input.as_ptr() as u32, input.len() as u32) };
        if !(1..=8_388_608).contains(&size) {
            return Err("无法连接网易网页，请检查网络或代理".into());
        }
        let mut bytes = vec![0; size as usize];
        if unsafe { read_response(bytes.as_mut_ptr() as u32, size as u32) } != size {
            return Err("网易网页响应读取失败".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "网易网页响应格式无效".into())
    }

    #[no_mangle]
    pub extern "C" fn alloc(len: u32) -> u32 {
        let bytes = vec![0u8; len as usize].into_boxed_slice();
        Box::into_raw(bytes) as *mut u8 as u32
    }

    #[no_mangle]
    pub unsafe extern "C" fn run(ptr: u32, len: u32) -> u64 {
        let input = unsafe {
            Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                ptr as *mut u8,
                len as usize,
            ))
        };
        let result = (|| {
            let input: Input =
                serde_json::from_slice(&input).map_err(|_| "网易标签请求格式无效")?;
            if input.action != "syncTags" {
                return Err("不支持的网易标签动作".to_owned());
            }
            let style = if input
                .session_path
                .to_ascii_lowercase()
                .contains("/coremail/")
            {
                ApiStyle::CoreMailJson
            } else {
                ApiStyle::Js6Form
            };
            sync(&Api {
                style,
                request: &network,
            })
        })();
        let result = match result {
            Ok(value) => serde_json::json!({"ok": value}),
            Err(error) => serde_json::json!({"error": error}),
        };
        let bytes = serde_json::to_vec(&result)
            .expect("serializable plugin result")
            .into_boxed_slice();
        let len = bytes.len() as u64;
        let ptr = Box::into_raw(bytes) as *mut u8 as u64;
        (ptr << 32) | len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_read_only_tag_requests_and_returns_normalized_relations() {
        let request = |req: Request<'_>| {
            let body = match req.query["func"].as_str() {
                "mbox:listTags" => {
                    assert_eq!(req.path, "/js6/s");
                    assert_eq!(req.method, "GET");
                    r#"{"code":"S_OK","var":[["project",{"alias":"Project"}]]}"#
                }
                "mbox:listMessages" => {
                    assert_eq!(req.path, "/js6/s");
                    assert_eq!(req.method, "POST");
                    assert_eq!(req.json.unwrap()["tag"], serde_json::json!(["project"]));
                    r#"{"code":"S_OK","var":{"messages":[{"id":"fixture","subject":"Fixture","messageId":"<fixture@example.test>","tag":["project"]}]}}"#
                }
                other => panic!("unexpected request {other}"),
            };
            Ok(Response {
                status: 200,
                content_type: "application/json".into(),
                body: body.into(),
            })
        };
        let result = sync(&Api {
            style: ApiStyle::Js6Form,
            request: &request,
        })
        .unwrap();
        assert_eq!(result.tags[0].name, "Project");
        assert_eq!(result.messages[0].message_id, "<fixture@example.test>");
        assert_eq!(
            result.messages[0].tag_ids,
            BTreeSet::from(["project".into()])
        );
    }
}
