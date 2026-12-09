use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::providers::ProviderProtocol;

pub(super) const MAX_CALLS: usize = 16;
const MAX_ARGUMENT_BYTES: usize = 96 * 1024;
const MAX_HISTORY_BYTES: usize = 512 * 1024;

#[derive(Default)]
struct CallParts {
    id: String,
    name: String,
    arguments: String,
    argument_value: Option<Value>,
}

pub(super) struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Option<Value>,
}

#[derive(Default)]
pub(super) struct Round {
    openai: BTreeMap<u64, CallParts>,
    block: BTreeMap<u64, Value>,
    input: BTreeMap<u64, String>,
    completed: HashSet<u64>,
    text: String,
    stop: Option<String>,
}

fn invalid() -> AppError {
    AppError::new(
        "chat_response",
        "The model returned an invalid tool call",
        true,
    )
}

fn append(target: &mut String, value: &Value, limit: usize) -> AppResult<()> {
    if let Some(value) = value.as_str() {
        if target.len() + value.len() > limit {
            return Err(invalid());
        }
        target.push_str(value);
    }
    Ok(())
}

fn append_unique(target: &mut String, value: &Value, limit: usize) -> AppResult<()> {
    let Some(text) = value.as_str().filter(|text| !text.is_empty()) else {
        return Ok(());
    };
    if target == text || (!target.is_empty() && target.contains(text)) {
        return Ok(());
    }
    append(target, &json!(text), limit)
}

fn textual_calls(text: &str) -> (String, Vec<(String, Value)>) {
    let mut content = String::new();
    let mut rest = text;
    let mut calls = Vec::new();
    while let Some(start) = rest.find("<tool_call>") {
        content.push_str(&rest[..start]);
        let after = &rest[start + "<tool_call>".len()..];
        let Some(end) = after.find("</tool_call>") else {
            content.push_str(&rest[start..]);
            rest = "";
            break;
        };
        if let Ok(value) = serde_json::from_str::<Value>(after[..end].trim()) {
            let mut parsed = Vec::new();
            collect_textual(value, &mut parsed);
            calls.extend(parsed);
        }
        rest = &after[end + "</tool_call>".len()..];
    }
    content.push_str(rest);
    (content.trim().to_owned(), calls)
}

fn collect_textual(value: Value, out: &mut Vec<(String, Value)>) {
    match value {
        Value::Array(items) => items
            .into_iter()
            .for_each(|item| collect_textual(item, out)),
        Value::Object(object) => {
            let Some(name) = object
                .get("name")
                .or_else(|| object.get("tool_name"))
                .or_else(|| object.get("tool"))
                .and_then(Value::as_str)
            else {
                return;
            };
            let arguments = object
                .get("arguments")
                .or_else(|| object.get("parameters"))
                .or_else(|| object.get("args"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let arguments = match arguments {
                Value::String(text) => serde_json::from_str::<Value>(&text).unwrap_or(json!({})),
                value => value,
            };
            out.push((name.to_owned(), arguments));
        }
        _ => {}
    }
}

fn index(value: &Value, maximum: usize) -> AppResult<u64> {
    value
        .as_u64()
        .filter(|index| *index < maximum as u64)
        .ok_or_else(invalid)
}

impl Round {
    pub(super) fn observe(&mut self, protocol: ProviderProtocol, value: &Value) -> AppResult<()> {
        let stop = match protocol {
            ProviderProtocol::Openai => {
                let choice = &value["choices"][0];
                let delta = &choice["delta"];
                append(&mut self.text, &delta["content"], MAX_HISTORY_BYTES)?;
                if let Some(calls) = delta["tool_calls"].as_array() {
                    for call in calls {
                        let number = call["index"].as_u64().unwrap_or(0);
                        if number >= MAX_CALLS as u64 {
                            return Err(invalid());
                        }
                        let parts = self.openai.entry(number).or_default();
                        append_unique(&mut parts.id, &call["id"], 192)?;
                        append_unique(&mut parts.name, &call["function"]["name"], 128)?;
                        if call["function"]["arguments"].is_string() {
                            let chunk = call["function"]["arguments"].as_str().unwrap_or_default();
                            if parts.arguments != chunk {
                                append(
                                    &mut parts.arguments,
                                    &call["function"]["arguments"],
                                    MAX_ARGUMENT_BYTES,
                                )?;
                            }
                        } else if call["function"]["arguments"].is_object()
                            || call["function"]["arguments"].is_array()
                        {
                            if call["function"]["arguments"].to_string().len() > MAX_ARGUMENT_BYTES
                            {
                                return Err(invalid());
                            }
                            parts.argument_value = Some(call["function"]["arguments"].clone());
                        }
                    }
                }
                choice["finish_reason"].as_str()
            }
            ProviderProtocol::Anthropic => match value["type"].as_str() {
                Some("content_block_start") => {
                    let idx = index(&value["index"], 64)?;
                    let block = &value["content_block"];
                    if block.to_string().len() > MAX_ARGUMENT_BYTES
                        || self.block.insert(idx, block.clone()).is_some()
                    {
                        return Err(invalid());
                    }
                    None
                }
                Some("content_block_delta") => {
                    self.anthropic_delta(value)?;
                    None
                }
                Some("content_block_stop") => {
                    let idx = index(&value["index"], 64)?;
                    self.completed.insert(idx);
                    None
                }
                Some("message_delta") => value["delta"]["stop_reason"].as_str(),
                _ => None,
            },
        };
        if let Some(stop) = stop {
            self.stop = Some(stop.to_owned());
        }
        Ok(())
    }

    fn anthropic_delta(&mut self, value: &Value) -> AppResult<()> {
        let delta = &value["delta"];
        // Some compatible endpoints emit text-only deltas without block frames.
        // They are still forwarded to the existing text streamer.
        let Some(idx) = value["index"].as_u64() else {
            return Ok(());
        };
        let Some(block) = self.block.get_mut(&idx) else {
            return Ok(());
        };
        let (field, limit) = match delta["type"].as_str() {
            Some("input_json_delta") => {
                return append(
                    self.input.entry(idx).or_default(),
                    &delta["partial_json"],
                    MAX_ARGUMENT_BYTES,
                )
            }
            Some("text_delta") => ("text", MAX_HISTORY_BYTES),
            Some("thinking_delta") => ("thinking", MAX_HISTORY_BYTES),
            Some("signature_delta") => ("signature", MAX_ARGUMENT_BYTES),
            _ => return Ok(()),
        };
        let mut text = block[field].as_str().unwrap_or_default().to_owned();
        append(&mut text, &delta[field], limit)?;
        block[field] = json!(text);
        Ok(())
    }

    pub(super) fn history(
        self,
        protocol: ProviderProtocol,
    ) -> AppResult<Option<(Value, Vec<ToolCall>)>> {
        let mut calls = Vec::new();
        let cut_off = matches!(self.stop.as_deref(), Some("length") | Some("max_tokens"));
        let assistant = match protocol {
            ProviderProtocol::Openai if self.openai.is_empty() => {
                let (content, textual) = textual_calls(&self.text);
                if textual.is_empty() {
                    return Ok(None);
                }
                let wire: Vec<_> = textual
                    .into_iter()
                    .enumerate()
                    .map(|(number, (name, arguments))| {
                        let id = format!("text-call-{number}");
                        let supplied = arguments.to_string();
                        calls.push(ToolCall {
                            id: id.clone(),
                            name: name.clone(),
                            arguments: Some(arguments),
                        });
                        json!({"id":id,"type":"function","function":{"name":name,"arguments":supplied}})
                    })
                    .collect();
                json!({"role":"assistant","content":content,"tool_calls":wire})
            }
            ProviderProtocol::Openai => {
                let wire: Vec<_> = self.openai.into_values().map(|parts| {
                    let supplied = if parts.arguments.is_empty() {
                        parts
                            .argument_value
                            .as_ref()
                            .map(Value::to_string)
                            .unwrap_or_default()
                    } else {
                        parts.arguments
                    };
                    let args = serde_json::from_str::<Value>(&supplied)
                        .ok()
                        .or(parts.argument_value)
                        .filter(Value::is_object);
                    let wire = json!({"id":parts.id,"type":"function","function":{"name":parts.name,"arguments":supplied}});
                    calls.push(ToolCall { id: parts.id, name: parts.name, arguments: args });
                    wire
                }).collect();
                json!({"role":"assistant","content":if self.text.is_empty() { Value::Null } else { json!(self.text) },"tool_calls":wire})
            }
            ProviderProtocol::Anthropic
                if !self.block.values().any(|block| block["type"] == "tool_use") =>
            {
                return Ok(None)
            }
            ProviderProtocol::Anthropic => {
                let mut blocks = Vec::new();
                for (idx, mut block) in self.block {
                    if !self.completed.contains(&idx) {
                        return Err(invalid());
                    }
                    if block["type"] == "tool_use" {
                        let args = if let Some(input) =
                            self.input.get(&idx).filter(|input| !input.is_empty())
                        {
                            serde_json::from_str::<Value>(input).ok()
                        } else {
                            block.get("input").cloned()
                        }
                        .filter(Value::is_object);
                        block["input"] = args.clone().unwrap_or_else(|| json!({}));
                        calls.push(ToolCall {
                            id: block["id"].as_str().unwrap_or_default().into(),
                            name: block["name"].as_str().unwrap_or_default().into(),
                            arguments: args,
                        });
                    }
                    blocks.push(block);
                }
                json!({"role":"assistant","content":blocks})
            }
        };
        let mut ids = HashSet::new();
        if (!calls.is_empty() && cut_off)
            || calls.len() > MAX_CALLS
            || assistant.to_string().len() > MAX_HISTORY_BYTES
            || calls.iter().any(|call| {
                call.id.is_empty()
                    || call.id.len() > 192
                    || call.name.is_empty()
                    || call.name.len() > 128
                    || !ids.insert(&call.id)
            })
        {
            return Err(invalid());
        }
        Ok(Some((assistant, calls)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(content: &str, stop: Option<&str>) -> Value {
        json!({"choices":[{"delta":{"content":content},"finish_reason":stop}]})
    }

    #[test]
    fn parses_textual_tool_calls_from_content() {
        let mut round = Round::default();
        round
            .observe(
                ProviderProtocol::Openai,
                &delta(
                    "Checking the web.\n<tool_call>{\"name\":\"web_search\",\"arguments\":{\"query\":\"Moscow weather\"}}</tool_call>",
                    Some("stop"),
                ),
            )
            .unwrap();
        let (assistant, calls) = round.history(ProviderProtocol::Openai).unwrap().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "web_search");
        assert_eq!(
            calls[0].arguments.as_ref().unwrap()["query"],
            "Moscow weather"
        );
        assert!(!assistant["content"].as_str().unwrap().contains("tool_call"));
    }

    #[test]
    fn parses_multiple_and_string_argument_textual_calls() {
        let mut round = Round::default();
        round
            .observe(
                ProviderProtocol::Openai,
                &delta(
                    "<tool_call>[{\"name\":\"fs_read\",\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"},{\"name\":\"fs_list\",\"arguments\":{\"path\":\".\"}}]</tool_call>",
                    None,
                ),
            )
            .unwrap();
        let (_, calls) = round.history(ProviderProtocol::Openai).unwrap().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].arguments.as_ref().unwrap()["path"], "a.txt");
        assert_eq!(calls[1].arguments.as_ref().unwrap()["path"], ".");
    }

    #[test]
    fn accepts_object_arguments_and_missing_finish_reason() {
        let mut round = Round::default();
        round
            .observe(
                ProviderProtocol::Openai,
                &json!({"choices":[{"delta":{"tool_calls":[{"id":"call-1","function":{"name":"fs_read","arguments":{"path":"notes.txt"}}}]}}]}),
            )
            .unwrap();
        let (_, calls) = round.history(ProviderProtocol::Openai).unwrap().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments.as_ref().unwrap()["path"], "notes.txt");
    }

    #[test]
    fn defaults_missing_index_and_does_not_duplicate_id_chunks() {
        let mut round = Round::default();
        for _ in 0..2 {
            round
                .observe(
                    ProviderProtocol::Openai,
                    &json!({"choices":[{"delta":{"tool_calls":[{"id":"call-9","function":{"name":"web_fetch","arguments":"{\"url\":\"https://example.com\"}"}}]}}]}),
                )
                .unwrap();
        }
        let (_, calls) = round.history(ProviderProtocol::Openai).unwrap().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call-9");
        assert_eq!(calls[0].name, "web_fetch");
        assert_eq!(
            calls[0].arguments.as_ref().unwrap()["url"],
            "https://example.com"
        );
    }

    #[test]
    fn keeps_plain_text_without_tool_blocks() {
        let mut round = Round::default();
        round
            .observe(
                ProviderProtocol::Openai,
                &delta("Just a normal answer with ~3°C.", Some("stop")),
            )
            .unwrap();
        assert!(round.history(ProviderProtocol::Openai).unwrap().is_none());
    }
}
