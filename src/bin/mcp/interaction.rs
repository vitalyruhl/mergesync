//! Advisory decisions only. Replies never execute CLI actions or grant permissions.
use super::{Arguments, PROTOCOLS, Server, Tool, VERSION, error, failure, result};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const MODERN: &str = "2026-07-28";
const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const CAPS: &str = "io.modelcontextprotocol/clientCapabilities";
const INFO: &str = "io.modelcontextprotocol/clientInfo";

#[derive(Default)]
pub(super) struct Forms {
    pub(super) legacy: bool,
    next: u64,
    pending: Option<Pending>,
}

struct Pending {
    id: Value,
    caller: Value,
    review: Value,
    deadline: Instant,
}

impl Forms {
    pub(super) fn remaining(&self) -> Option<Duration> {
        self.pending
            .as_ref()
            .map(|p| p.deadline.saturating_duration_since(Instant::now()))
    }

    pub(super) fn expire(&mut self) -> Option<Value> {
        if self.remaining() != Some(Duration::ZERO) {
            return None;
        }
        let p = self.pending.take()?;
        Some(error(p.caller, -32000, "Elicitation timed out"))
    }

    pub(super) fn cancel(&mut self, caller: &Value) {
        if self.pending.as_ref().is_some_and(|p| p.caller == *caller) {
            self.pending = None;
        }
    }

    pub(super) fn matches(&self, msg: &Value) -> bool {
        self.pending.as_ref().is_some_and(|p| msg["id"] == p.id)
    }
}

pub(super) fn accepts_forms(capabilities: &Value) -> bool {
    capabilities["elicitation"]
        .as_object()
        .is_some_and(|c| c.is_empty() || c.get("form").is_some_and(Value::is_object))
}

fn form(data: &Value) -> Value {
    let count = &data["count"];
    let message = if data["history_bound"] == true {
        format!(
            "This profile has local history. Review {count} nested .syncignore file(s). Keeping legacy exclusions preserves the old selection. Inclusion requires a compatible history. No settings will change."
        )
    } else {
        format!(
            "Choose whether to exclude {count} nested .syncignore file(s) or include them as data. Compatible peers are required. No settings will change."
        )
    };
    json!({"method":"elicitation/create","params":{"mode":"form","message":message,
        "requestedSchema":{"type":"object","properties":{"choice":{"type":"string","title":"Nested .syncignore files","enum":["legacy","include"]}},"required":["choice"]}}})
}

fn choice(answer: &Value) -> Option<Value> {
    let value = match answer["action"].as_str()? {
        "cancel" | "decline" if answer["content"].is_null() => "cancel",
        "accept" if answer["content"].as_object()?.len() == 1 => {
            match answer["content"]["choice"].as_str()? {
                c @ ("legacy" | "include") => c,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(result(
        json!({"choice":value,"applied":false,"next":match value {
            "legacy"=>"mergesync config upgrade legacy",
            "include"=>"mergesync config upgrade --dry-run",
            _=>"cancelled"
        }}),
        false,
    ))
}

fn reply(id: &Value, mut body: Value, modern: bool) -> Value {
    if modern {
        if body.get("resultType").is_none() {
            body["resultType"] = json!("complete");
        }
        // Discovery clients use these fields to identify cacheable response types.
        // Never reuse a tool list across local profiles or a change of permissions.
        if body.get("supportedVersions").is_some() || body.get("tools").is_some() {
            body["ttlMs"] = json!(0);
            body["cacheScope"] = json!("private");
        }
        body["_meta"]["io.modelcontextprotocol/serverInfo"] =
            json!({"name":"mergesync-mcp","version":VERSION});
    }
    let response = json!({"jsonrpc":"2.0","id":id,"result":body});
    if response.to_string().len() > super::LIMIT {
        return error(id.clone(), -32603, "Result too large");
    }
    response
}

impl Server {
    pub(super) fn answer_form(&mut self, msg: &Value) -> Value {
        let p = self.forms.pending.take().expect("checked response id");
        let body = match self.call(Arguments::Ordinary(Tool::ConfigCheck)) {
            Err(e) => failure(e, self.mode()),
            Ok(data) if data["review"] != p.review || Instant::now() >= p.deadline => {
                failure(mergesync::Error::Sync("PROFILE_CHANGED"), self.mode())
            }
            Ok(_) => match choice(&msg["result"]) {
                Some(v) if msg.get("error").is_none() => v,
                _ => return error(p.caller, -32602, "Invalid elicitation response"),
            },
        };
        reply(&p.caller, body, false)
    }

    pub(super) fn dispatch(&mut self, id: &Value, method: &str, mut params: Value) -> Value {
        let bad = || error(id.clone(), -32602, "Invalid parameters");
        let meta = &params["_meta"];
        let modern = meta.get(PROTOCOL).is_some();
        let mut forms = self.forms.legacy;
        if modern {
            if meta[PROTOCOL] != MODERN {
                let mut e = error(id.clone(), -32022, "Unsupported protocol version");
                e["error"]["data"] = json!({"requested":meta[PROTOCOL],"supported":[MODERN]});
                return e;
            }
            if !meta[CAPS].is_object()
                || !meta[INFO]["name"].is_string()
                || !meta[INFO]["version"].is_string()
            {
                return bad();
            }
            forms = accepts_forms(&meta[CAPS]);
            if method == "server/discover" {
                let supported: Vec<_> = std::iter::once(MODERN).chain(PROTOCOLS).collect();
                return reply(
                    id,
                    json!({"supportedVersions":supported,"capabilities":{"tools":{}}}),
                    true,
                );
            }
        }
        let ask = method == "tools/call"
            && params["name"] == "mergesync_config_check"
            && params["arguments"]["ask"] == true;
        let retry =
            if params.get("requestState").is_some() || params.get("inputResponses").is_some() {
                if !modern || !ask || !forms {
                    return bad();
                }
                let Some(obj) = params.as_object_mut() else {
                    return bad();
                };
                Some((
                    obj.remove("requestState").unwrap_or_default(),
                    obj.remove("inputResponses").unwrap_or_default(),
                ))
            } else {
                None
            };
        let body = match self.request(method, params, modern) {
            Ok(data) => data,
            Err((code, message)) => return error(id.clone(), code, message),
        };
        let report = &body["structuredContent"];
        let eligible =
            ask && forms && report["ready"] == true && report["decision_required"] == true;
        if let Some((state, responses)) = retry {
            // State only binds a read-only recommendation to the recomputed preview.
            if !eligible
                || !state.is_string()
                || state != report["review"]
                || responses.as_object().map(|r| r.len()) != Some(1)
            {
                return bad();
            }
            return match choice(&responses["selection"]) {
                Some(out) => reply(id, out, true),
                None => bad(),
            };
        }
        if !eligible {
            return reply(id, body, modern);
        }
        let mut request = form(report);
        if modern {
            return reply(
                id,
                json!({"resultType":"input_required","requestState":report["review"],
                "inputRequests":{"selection":request}}),
                true,
            );
        }
        if self.forms.pending.is_some() {
            return error(id.clone(), -32000, "Another form is pending");
        }
        self.forms.next += 1;
        request["id"] = json!(format!("selection-{}", self.forms.next));
        request["jsonrpc"] = json!("2.0");
        self.forms.pending = Some(Pending {
            id: request["id"].clone(),
            caller: id.clone(),
            review: report["review"].clone(),
            deadline: Instant::now() + Duration::from_secs(300),
        });
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_form_releases_only_its_original_call() {
        let mut forms = Forms {
            pending: Some(Pending {
                id: json!("selection-1"),
                caller: json!(8),
                review: json!("test"),
                deadline: Instant::now(),
            }),
            ..Forms::default()
        };
        forms.cancel(&json!(9));
        let expired = forms.expire().unwrap();
        assert_eq!(expired["id"], 8);
        assert_eq!(expired["error"]["code"], -32000);
        assert!(forms.expire().is_none());
        assert!(!forms.matches(&json!({"id":"selection-1"})));
    }
}
