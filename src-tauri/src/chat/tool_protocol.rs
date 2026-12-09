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
                        let number = index(&call["index"], MAX_CALLS)?;
                        let parts = self.openai.entry(number).or_default();
                        append(&mut parts.id, &call["id"], 192)?;
                        append(&mut parts.name, &call["function"]["name"], 128)?;
                        append(
                            &mut parts.arguments,
                            &call["function"]["arguments"],
                            MAX_ARGUMENT_BYTES,
                        )?;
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
        let assistant = match protocol {
            ProviderProtocol::Openai if self.openai.is_empty() => return Ok(None),
            ProviderProtocol::Openai => {
                if self.stop.as_deref() != Some("tool_calls") {
                    return Err(invalid());
                }
                let wire: Vec<_> = self.openai.into_values().map(|parts| {
                    let supplied = parts.arguments;
                    let args = serde_json::from_str::<Value>(&supplied).ok().filter(Value::is_object);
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
                if self.stop.as_deref() != Some("tool_use") {
                    return Err(invalid());
                }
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
        if calls.len() > MAX_CALLS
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
