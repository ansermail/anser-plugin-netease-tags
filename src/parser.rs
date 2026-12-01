use super::*;
use quick_xml::{events::Event, Reader};
use serde_json::json;

pub(super) const SESSION_REQUIRED: &str = "sessionRequired";

pub(super) fn read_reply(status: u16, content_type: &str, text: &str) -> Result<Value> {
    if matches!(status, 401 | 403) {
        return Err(SESSION_REQUIRED.into());
    }
    let body = parse_body(text)
        .map_err(|_| format!("网易网页返回了无法识别的数据（HTTP {status}，{content_type}）"))?;
    let code = body
        .get("code")
        .or_else(|| body.get("error_code"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let failed = body.get("suc").and_then(Value::as_bool) == Some(false)
        || (!code.is_empty() && code != "S_OK");
    if !(200..300).contains(&status) || failed {
        return Err(classify_error(&body, status));
    }
    Ok(body)
}

fn parse_body(text: &str) -> Result<Value> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err("网易网页返回了空响应".into());
    }
    if text.starts_with('<') {
        if let Some(value) = parse_xml(text) {
            return Ok(value);
        }
    }
    if let Ok(value) = serde_json::from_str(text) {
        return Ok(value);
    }
    let converted = js_object_to_json(text).ok_or("网易网页响应无法解析")?;
    serde_json::from_str(&converted).map_err(|_| "网易网页响应无法解析".into())
}

#[derive(Clone)]
struct XmlNode {
    tag: String,
    name: Option<String>,
    value: Value,
}

struct XmlFrame {
    tag: String,
    name: Option<String>,
    children: Vec<XmlNode>,
    text: String,
}

fn parse_xml(text: &str) -> Option<Value> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<XmlFrame> = Vec::new();
    let mut root = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                let tag = start.name().as_ref().to_owned();
                let name = xml_name(&start);
                stack.push(XmlFrame {
                    tag,
                    name,
                    children: Vec::new(),
                    text: String::new(),
                });
            }
            Ok(Event::Empty(empty)) => {
                let tag = empty.name().as_ref().to_owned();
                let node = finish_xml_frame(XmlFrame {
                    tag,
                    name: xml_name(&empty),
                    children: Vec::new(),
                    text: String::new(),
                });
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node.value),
                }
            }
            Ok(Event::Text(value)) => {
                if let Some(frame) = stack.last_mut() {
                    match quick_xml::escape::unescape(&value) {
                        Ok(text) => frame.text.push_str(&text),
                        Err(_) => frame.text.push_str(&value),
                    }
                }
            }
            Ok(Event::CData(value)) => {
                if let Some(frame) = stack.last_mut() {
                    frame.text.push_str(value.as_ref());
                }
            }
            Ok(Event::GeneralRef(value)) => {
                if let Some(frame) = stack.last_mut() {
                    let raw = format!("&{};", value.xml10_content());
                    if let Ok(text) = quick_xml::escape::unescape(&raw) {
                        frame.text.push_str(&text);
                    }
                }
            }
            Ok(Event::End(_)) => {
                let frame = stack.pop()?;
                let node = finish_xml_frame(frame);
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root = Some(node.value),
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    root
}

fn xml_name(element: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    element
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.as_ref() == "name")
        .and_then(|attribute| {
            attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
        })
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn finish_xml_frame(frame: XmlFrame) -> XmlNode {
    let value = match frame.tag.as_str() {
        "string" | "date" => Value::String(frame.text.trim().to_owned()),
        "int" | "long" | "number" => {
            let text = frame.text.trim();
            text.parse::<i64>()
                .map(Value::from)
                .unwrap_or_else(|_| Value::String(text.to_owned()))
        }
        "float" | "double" => {
            let text = frame.text.trim();
            text.parse::<f64>()
                .map(Value::from)
                .unwrap_or_else(|_| Value::String(text.to_owned()))
        }
        "boolean" => Value::Bool(matches!(frame.text.trim(), "true" | "1")),
        "null" => Value::Null,
        "array" => Value::Array(
            frame
                .children
                .iter()
                .map(|child| child.value.clone())
                .collect(),
        ),
        _ if !frame.children.is_empty() => {
            let mut map = serde_json::Map::new();
            for child in frame.children {
                let key = child
                    .name
                    .clone()
                    .filter(|name| !name.is_empty())
                    .unwrap_or(child.tag);
                map.insert(key, child.value);
            }
            Value::Object(map)
        }
        _ => Value::String(frame.text.trim().to_owned()),
    };
    XmlNode {
        tag: frame.tag,
        name: frame.name,
        value,
    }
}

/// Netease often replies with a JavaScript object literal (`{'code':'S_OK'}`)
/// instead of strict JSON. Convert the narrow literal shape we consume.
fn js_object_to_json(input: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len() + 16);
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\'' => {
                out.push('"');
                let mut closed = false;
                while let Some(value) = chars.next() {
                    match value {
                        '\\' => {
                            let next = chars.next()?;
                            match next {
                                '\'' => out.push('\''),
                                'n' => out.push_str("\\n"),
                                'r' => out.push_str("\\r"),
                                't' => out.push_str("\\t"),
                                other => {
                                    out.push('\\');
                                    out.push(other);
                                }
                            }
                        }
                        '"' => out.push_str("\\\""),
                        '\'' => {
                            closed = true;
                            break;
                        }
                        other => out.push(other),
                    }
                }
                if !closed {
                    return None;
                }
                out.push('"');
            }
            '"' => {
                out.push('"');
                let mut escaped = false;
                let mut closed = false;
                while let Some(value) = chars.next() {
                    if escaped {
                        out.push(value);
                        escaped = false;
                    } else if value == '\\' {
                        out.push(value);
                        escaped = true;
                    } else {
                        out.push(value);
                        if value == '"' {
                            closed = true;
                            break;
                        }
                    }
                }
                if !closed {
                    return None;
                }
            }
            value if value.is_alphanumeric() || value == '_' || value == '$' => {
                let mut token = String::from(value);
                while let Some(&next) = chars.peek() {
                    if next.is_alphanumeric() || next == '_' || next == '$' || next == '.' {
                        token.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let mut lookahead = chars.clone();
                while let Some(&next) = lookahead.peek() {
                    if next.is_whitespace() {
                        lookahead.next();
                    } else {
                        break;
                    }
                }
                let key = lookahead.peek() == Some(&':')
                    && !token.starts_with(|value: char| value.is_ascii_digit())
                    && !matches!(
                        token.as_str(),
                        "true" | "false" | "null" | "undefined" | "NaN" | "Infinity"
                    );
                if key {
                    out.push('"');
                    out.push_str(&token);
                    out.push('"');
                } else if token == "undefined" {
                    out.push_str("null");
                } else {
                    out.push_str(&token);
                }
            }
            ',' => {
                let mut lookahead = chars.clone();
                while let Some(&next) = lookahead.peek() {
                    if next.is_whitespace() {
                        lookahead.next();
                    } else {
                        break;
                    }
                }
                if !matches!(lookahead.peek(), Some('}') | Some(']')) {
                    out.push(',');
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn classify_error(body: &Value, status: u16) -> String {
    let code = body
        .get("code")
        .or_else(|| body.get("error_code"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let message = body
        .get("message")
        .or_else(|| body.get("desc"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if matches!(
        code,
        "FA_INVALID_SESSION" | "FA_UNAUTHORIZED" | "FA_SECURITY" | "NOT_LOGIN"
    ) {
        return SESSION_REQUIRED.into();
    }
    if !message.is_empty() {
        return format!("网易网页返回错误：{message}");
    }
    if !code.is_empty() {
        return format!("网易网页返回错误：{code}");
    }
    format!("网易网页请求失败（HTTP {status}）")
}

fn parse_color(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        let text = text.trim();
        if text.len() == 7
            && text.starts_with('#')
            && text[1..].chars().all(|c| c.is_ascii_hexdigit())
        {
            return text.to_ascii_uppercase();
        }
        if text.len() == 6 && text.chars().all(|c| c.is_ascii_hexdigit()) {
            return format!("#{}", text.to_ascii_uppercase());
        }
    }
    String::new()
}

fn text_field(value: &Value, names: &[&str]) -> String {
    for name in names {
        if let Some(value) = value.get(*name) {
            if let Some(text) = value.as_str() {
                return text.trim().to_owned();
            }
            if let Some(number) = value.as_i64() {
                return number.to_string();
            }
        }
    }
    String::new()
}

fn bool_field(value: &Value, names: &[&str]) -> bool {
    for name in names {
        if let Some(value) = value.get(*name) {
            if let Some(value) = value.as_bool() {
                return value;
            }
            if let Some(value) = value.as_i64() {
                return value != 0;
            }
            if let Some(value) = value.as_str() {
                return matches!(value, "1" | "true" | "yes");
            }
        }
    }
    false
}

fn tag_entry(entry: &Value) -> Option<(String, Value)> {
    if let Some(pair) = entry.as_array() {
        let raw = pair.first()?.as_str()?.trim();
        if raw.is_empty() {
            return None;
        }
        return Some((raw.to_owned(), pair.get(1).cloned().unwrap_or(Value::Null)));
    }
    let id = text_field(entry, &["id", "name", "tagName"]);
    (!id.is_empty()).then(|| (id, entry.clone()))
}

fn parse_tags(value: &Value) -> Vec<RemoteTag> {
    let var = value.get("var").unwrap_or(value);
    let list = if let Some(list) = var.as_array() {
        list
    } else if let Some(list) = ["tags", "list", "data"]
        .iter()
        .find_map(|key| var.get(*key).and_then(Value::as_array))
    {
        list
    } else {
        return Vec::new();
    };
    let entries = list.iter().filter_map(tag_entry).collect::<Vec<_>>();
    let mut groups: BTreeMap<String, (String, i64)> = BTreeMap::new();
    for (id, meta) in &entries {
        if is_tag_group(id, meta) {
            groups.insert(
                id.clone(),
                (
                    text_field(meta, &["alias", "displayName", "name"]),
                    meta.get("sort").and_then(Value::as_i64).unwrap_or(0),
                ),
            );
        }
    }
    let mut tags = Vec::new();
    for (index, (remote_id, meta)) in entries.into_iter().enumerate() {
        if remote_id.is_empty()
            || remote_id.to_ascii_lowercase().starts_with("%st_")
            || is_tag_group(&remote_id, &meta)
        {
            continue;
        }
        let alias = text_field(&meta, &["alias", "displayName", "name", "tagName"]);
        let name = if alias.is_empty() {
            remote_id.clone()
        } else {
            alias
        };
        let group_id = text_field(&meta, &["group", "groupId"]);
        let (group_name, group_position) = groups.get(&group_id).cloned().unwrap_or_default();
        tags.push(RemoteTag {
            name,
            remote_id,
            color: tag_color(&meta),
            group_name,
            group_position,
            is_system: bool_field(&meta, &["sys", "isSystem"]),
            is_hidden: bool_field(&meta, &["hidden"])
                || (meta.get("show").is_some() && !bool_field(&meta, &["show"])),
            position: meta
                .get("sort")
                .and_then(Value::as_i64)
                .unwrap_or(index as i64),
        });
    }
    tags
}

fn tag_color(meta: &Value) -> String {
    for key in ["realColor", "color"] {
        if let Some(value) = meta.get(key).filter(|value| value.is_string()) {
            let color = parse_color(value);
            if !color.is_empty() {
                return color;
            }
        }
    }
    String::new()
}

fn is_tag_group(remote_id: &str, _meta: &Value) -> bool {
    remote_id.to_ascii_lowercase().starts_with("%ts-g-")
}

fn find_message_array(value: &Value) -> Option<&Vec<Value>> {
    if let Some(list) = value.as_array() {
        if list.iter().any(|entry| {
            entry.is_object()
                && entry.get("id").is_some()
                && (entry.get("subject").is_some()
                    || entry.get("from").is_some()
                    || entry.get("sentDate").is_some())
        }) {
            return Some(list);
        }
        for entry in list {
            if let Some(found) = find_message_array(entry) {
                return Some(found);
            }
        }
        return None;
    }
    let object = value.as_object()?;
    for key in ["messages", "list", "mailList", "messageList", "data", "var"] {
        if let Some(found) = object.get(key).and_then(find_message_array) {
            return Some(found);
        }
    }
    None
}

fn parse_message_tags(value: &Value) -> Vec<String> {
    let mut tags = Vec::new();
    if let Some(list) = value.as_array() {
        for item in list {
            if let Some(name) = item.as_str() {
                if !name.trim().is_empty() {
                    tags.push(name.trim().to_owned());
                }
            } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                if !name.trim().is_empty() {
                    tags.push(name.trim().to_owned());
                }
            }
        }
    } else if let Some(name) = value.as_str() {
        if !name.trim().is_empty() {
            tags.push(name.trim().to_owned());
        }
    }
    tags
}

fn parse_messages(value: &Value, fallback_tag: &str) -> Vec<RemoteMessage> {
    let Some(list) = find_message_array(value) else {
        return Vec::new();
    };
    let mut messages = Vec::new();
    for entry in list {
        let mid = text_field(entry, &["id", "mid", "mailId"]);
        if mid.is_empty() {
            continue;
        }
        let raw_tags = entry.get("tag").or_else(|| entry.get("tags"));
        let mut tags = raw_tags.map(parse_message_tags).unwrap_or_default();
        if tags.is_empty() && raw_tags.is_none_or(Value::is_null) {
            tags.push(fallback_tag.to_owned());
        }
        let size = entry
            .get("size")
            .and_then(Value::as_i64)
            .or_else(|| text_field(entry, &["size"]).parse::<i64>().ok());
        messages.push(RemoteMessage {
            mid,
            message_id: text_field(
                entry,
                &[
                    "messageId",
                    "message-id",
                    "messageID",
                    "headerMessageId",
                    "hmid",
                ],
            ),
            subject: text_field(entry, &["subject"]),
            from: text_field(entry, &["from", "sender"]),
            sent_date: text_field(entry, &["sentDate", "date", "receivedDate"]),
            size,
            tags,
        });
    }
    messages
}

pub(super) fn list_tags(api: &Api) -> Result<Vec<RemoteTag>> {
    let body = json!({"stats": true, "threads": true, "threadSupportTag": true});
    let value = api.call("mbox:listTags", &body)?;
    Ok(parse_tags(&value))
}

pub(super) fn list_messages(
    api: &Api,
    tag_id: &str,
    fallback: &str,
    start: usize,
) -> Result<(Vec<RemoteMessage>, usize)> {
    let body = json!({
        "fid": 1,
        "start": start,
        "limit": PAGE_SIZE,
        "mode": "count",
        "order": "receivedDate",
        "desc": true,
        "returnTotal": true,
        "summaryWindowSize": PAGE_SIZE,
        "skipLockedFolders": false,
        "mboxa": "",
        "topFirst": true,
        "filterFlags": {},
        "returnTag": true,
        "tag": [tag_id]
    });
    let value = match api.call_json_post("mbox:listMessages", &body) {
        Ok(value) => value,
        Err(error) if error != SESSION_REQUIRED => {
            let mut retry = body.clone();
            if let Some(object) = retry.as_object_mut() {
                object.remove("returnTag");
            }
            api.call_json_post("mbox:listMessages", &retry)?
        }
        Err(error) => return Err(error),
    };
    let total = value
        .get("var")
        .and_then(|value| value.get("total"))
        .or_else(|| value.get("total"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    Ok((parse_messages(&value, fallback), total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tag_pairs_and_objects() {
        let tags = parse_tags(&json!({
            "var": [
                ["项目", {"color": "#12ab34", "show": true, "sys": false}],
                {"name": "客户", "color": "ff0000", "hidden": true}
            ]
        }));
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].name, "项目");
        assert_eq!(tags[0].color, "#12AB34");
        assert!(!tags[0].is_hidden);
        assert_eq!(tags[1].color, "#FF0000");
        assert!(tags[1].is_hidden);
    }

    #[test]
    fn parses_nested_tag_list_and_does_not_invent_tags_for_empty_arrays() {
        let tags = parse_tags(&json!({"var": {"tags": [{"name": "跟进", "color": "00aa00"}]}}));
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "跟进");
        let messages = parse_messages(
            &json!({"var": [{"id": "1", "subject": "无标签", "tag": []}]}),
            "当前标签",
        );
        assert!(messages[0].tags.is_empty());
    }

    #[test]
    fn parses_single_quoted_js_responses() {
        let value =
            parse_body("{\n'code':'S_OK',\n'var':[['项目',{'color':'#12ab34','show':true}],],\n}")
                .unwrap();
        assert_eq!(value["code"], "S_OK");
        let tags = parse_tags(&value);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "项目");
        assert_eq!(tags[0].color, "#12AB34");
        let error = parse_body("{'code':'FA_SECURITY'}").unwrap();
        assert_eq!(error["code"], "FA_SECURITY");
        let quoted = parse_body(r#"{"name":"O'Neil","quote":"a\"b"}"#).unwrap();
        assert_eq!(quoted["name"], "O'Neil");
        assert_eq!(quoted["quote"], "a\"b");
    }

    #[test]
    fn recognizes_session_rejection_in_successful_http_response() {
        let rejected = "<result><code>FA_INVALID_SESSION</code></result>";
        assert_eq!(
            read_reply(200, "text/xml", rejected).unwrap_err(),
            SESSION_REQUIRED
        );
        assert_eq!(
            read_reply(401, "text/html", "").unwrap_err(),
            SESSION_REQUIRED
        );
    }

    #[test]
    fn parses_js6_xml_tags_groups_and_placeholders() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<result><code>S_OK</code><array name="var">
<array><string>%st_n_19_09%</string><null /></array>
<array><string>gpt</string><object><int name="color">0</int></object></array>
<array><string>%TS-G-COMMON-类型%</string><object>
<string name="alias">类型</string><string name="id">%TS-G-COMMON-类型%</string>
<boolean name="multi">true</boolean><int name="sort">1</int></object></array>
<array><string>%TS-TAG-COMMON-账单%</string><object>
<string name="alias">账单</string><string name="group">%TS-G-COMMON-类型%</string>
<string name="id">%TS-TAG-COMMON-账单%</string><string name="realColor">#9E8A77</string>
<int name="sort">1</int></object></array>
</array></result>"#;
        let value = parse_body(xml).unwrap();
        assert_eq!(value["code"], "S_OK");
        let tags = parse_tags(&value);
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].name, "gpt");
        assert_eq!(tags[0].group_name, "");
        assert_eq!(tags[1].name, "账单");
        assert_eq!(tags[1].remote_id, "%TS-TAG-COMMON-账单%");
        assert_eq!(tags[1].group_name, "类型");
        assert_eq!(tags[1].group_position, 1);
        assert_eq!(tags[1].color, "#9E8A77");
    }

    #[test]
    fn parses_enterprise_js6_tag_without_a_group() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<result><code>S_OK</code><array name="var"><array><string>测试标签</string><object>
<int name="color">8</int><int name="groupId">0</int><int name="show">1</int>
<int name="sort">0</int><boolean name="sys">false</boolean>
</object></array></array></result>"#;
        let tags = parse_tags(&parse_body(xml).unwrap());
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "测试标签");
        assert_eq!(tags[0].group_name, "");
        assert_eq!(tags[0].color, "");
    }

    #[test]
    fn parses_js6_xml_messages_and_empty_tag_results() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<result><code>S_OK</code><object name="var"><int name="total">2</int>
<array name="messages">
<object><string name="id">mid-1</string><string name="subject">发票</string>
<string name="hmid">&lt;a@example.com&gt;</string>
<array name="tag"><string>%st_n_19_09%</string><string>gpt</string></array></object>
</array></object></result>"#;
        let messages = parse_messages(&parse_body(xml).unwrap(), "gpt");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].mid, "mid-1");
        assert_eq!(messages[0].message_id, "<a@example.com>");
        assert_eq!(messages[0].tags, vec!["%st_n_19_09%", "gpt"]);

        let empty = parse_body(
            r#"<result><code>S_OK</code><object name="var"><int name="total">0</int></object></result>"#,
        )
        .unwrap();
        assert!(parse_messages(&empty, "账单").is_empty());
    }

    #[test]
    fn parses_tagged_messages_and_uses_fallback_tag() {
        let messages = parse_messages(
            &json!({
                "var": {
                    "total": 2,
                    "messages": [
                        {"id": "mid-1", "subject": "发票", "from": "A <a@example.com>",
                         "sentDate": "2026-11-30 10:00:00", "size": 1234,
                         "tag": ["项目"]},
                        {"id": 2, "subject": "账单", "sentDate": 1764468000, "size": "99"}
                    ]
                }
            }),
            "客户",
        );
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].tags, vec!["项目"]);
        assert_eq!(messages[1].mid, "2");
        assert_eq!(messages[1].tags, vec!["客户"]);
        assert_eq!(messages[1].size, Some(99));
    }
}
