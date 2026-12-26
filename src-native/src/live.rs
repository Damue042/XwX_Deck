use super::*;

fn reconcile_tool_arguments(item: &mut Value, sent: &str) -> Result<()> {
    if item["type"] != "function_call" || text(item, "arguments").starts_with(sent) {
        return Ok(());
    }
    let emitted =
        serde_json::from_str::<Value>(sent).map_err(|_| "工具参数增量与最终回复不一致")?;
    let final_value =
        serde_json::from_str::<Value>(text(item, "arguments")).map_err(|_| "最终工具参数无效")?;
    if !emitted.is_object() || emitted != final_value {
        return Err("工具参数增量与最终回复不一致".into());
    }
    // Messages input is parsed before Responses conversion. JSON key order and
    // escaping may change, but already emitted argument bytes must stay stable.
    item["arguments"] = json!(sent);
    Ok(())
}
fn check_gemini_parallel_tools(
    context: &protocol::ToolContext,
    seen: &mut std::collections::BTreeSet<u64>,
    delta: &Value,
) -> Result<()> {
    if !context.gemini_single_tool {
        return Ok(());
    }
    for call in delta["choices"][0]["delta"]["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
    {
        seen.insert(call["index"].as_u64().ok_or("Gemini 工具调用序号无效")?);
        if seen.len() > 1 {
            return Err(
                "Gemini 返回并行工具调用，但本次请求只允许单个工具；未执行或丢弃工具".into(),
            );
        }
    }
    Ok(())
}
fn next_sse_block(pending: &mut Vec<u8>) -> Option<Vec<u8>> {
    let boundary = [
        pending
            .windows(2)
            .position(|window| window == b"\n\n")
            .map(|end| (end, 2)),
        pending
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|end| (end, 4)),
    ]
    .into_iter()
    .flatten()
    .min_by_key(|(end, _)| *end)?;
    Some(pending.drain(..boundary.0 + boundary.1).collect())
}
fn finish_gemini_stream(stream: &gemini_outbound::Stream, pending: &[u8]) -> Result<Value> {
    let tail = std::str::from_utf8(pending).map_err(|_| "Gemini SSE 末尾编码不完整")?;
    if tail
        .lines()
        .any(|line| !line.trim().is_empty() && !line.starts_with(':'))
    {
        return Err("Gemini SSE 数据帧未完整结束，回复未完成".into());
    }
    // Keep generated call IDs from the same incremental parser. Re-parsing
    // creates a different ID when the upstream omitted its own native ID.
    stream.finish()
}
fn sse_json(wire: &str, data: &str) -> Result<Option<Value>> {
    if data.trim().is_empty() || data.trim() == "[DONE]" {
        return Ok(None);
    }
    match serde_json::from_str(data) {
        Ok(value) => Ok(Some(value)),
        Err(_) if wire == "gemini" => Err("Gemini SSE JSON 损坏，回复未完成".into()),
        Err(_) => Ok(None),
    }
}
fn frame(event: &str, value: Value, raw: &mut Vec<u8>) -> axum::body::Bytes {
    let bytes = format!("event: {event}\ndata: {value}\n\n");
    raw.extend_from_slice(bytes.as_bytes());
    bytes.into()
}
fn delta(wire: &str, value: &Value) -> String {
    match wire {
        "gemini" => value["candidates"][0]["content"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["thought"] != true)
            .filter_map(|part| part["text"].as_str())
            .collect(),
        "chat-completions" => value["choices"][0]["delta"]["content"]
            .as_str()
            .unwrap_or("")
            .into(),
        "responses" => {
            if value["type"] == "response.output_text.delta" {
                text(value, "delta").into()
            } else {
                String::new()
            }
        }
        _ => {
            if value["type"] == "content_block_delta" && value["delta"]["type"] == "text_delta" {
                text(&value["delta"], "text").into()
            } else {
                String::new()
            }
        }
    }
}
pub(super) fn claude(
    response: reqwest::Response,
    mut capture: storage::Capture,
    response_context: ResponseContext,
    body: Value,
    model: String,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Response {
    let ResponseContext {
        tools: context,
        provider,
        root,
        session,
    } = response_context;
    let wire = capture.wire.clone();
    let upstream_sse = response
        .headers()
        .get("content-type")
        .and_then(|s| s.to_str().ok())
        .is_some_and(|s| s.contains("text/event-stream"));
    let stopped = client_messages::trace_stopped(&client_messages::language(&capture.store));
    let stream = async_stream::stream! {
          let mut client_raw=vec![];let mut upstream=response.bytes_stream();let mut raw=vec![];let mut pending=vec![];let mut sent=String::new();let mut started=false;let mut text_open=false;let mut gemini=gemini_outbound::Stream::for_context(&context);
          loop {
              let next=tokio::select!{_ = cancel.changed()=>{capture.record["error"]=json!(stopped);yield Ok::<_,std::io::Error>(frame("error",json!({"type":"error","error":{"type":"api_error","message":stopped}}),&mut client_raw));return;},next=upstream_wait::next(&mut upstream)=>next};
              let Some(next)=next else{break;};
              let bytes=match next {Ok(bytes)=>bytes,Err(error)=>{capture.record["error"]=json!(error.to_string());yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":error.to_string()}}),&mut client_raw));return;}};
              if raw.len()+bytes.len()>32*1024*1024{yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":"转换响应超过 32 MB 上限"}}),&mut client_raw));return;}
              if wire!="gemini"{capture.chunk(&bytes);}raw.extend_from_slice(&bytes);
              if !upstream_sse{continue;}
              pending.extend_from_slice(&bytes);
              while let Some(block)=next_sse_block(&mut pending) {
                  let block=match std::str::from_utf8(&block){Ok(s)=>s,Err(_)=>{yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":"上游 SSE 不是有效 UTF-8"}}),&mut client_raw));return;}};
                  let data=block.lines().filter_map(|l|l.strip_prefix("data:").map(str::trim_start)).collect::<Vec<_>>().join("\n");
                  let value=match sse_json(&wire,&data){Ok(Some(value))=>value,Ok(None)=>continue,Err(error)=>{yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":error}}),&mut client_raw));return;}};
                  if value["type"]=="error"||value["error"].is_object(){yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":"上游返回错误，响应未完成"}}),&mut client_raw));return;}
                  if wire=="gemini"{if let Err(error)=gemini.push(&value){yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":error}}),&mut client_raw));return;}}
                  let chunk=delta(&wire,&value);if chunk.is_empty(){continue;}
                  if !started{started=true;yield Ok(frame("message_start",json!({"type":"message_start","message":{"id":format!("msg_stream_{}",millis()),"type":"message","role":"assistant","model":model,"content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":0,"output_tokens":0}}}),&mut client_raw));}
                  if !text_open{text_open=true;yield Ok(frame("content_block_start",json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),&mut client_raw));}
                  sent.push_str(&chunk);yield Ok(frame("content_block_delta",json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":chunk}}),&mut client_raw));
              }
          }
          let parsed=if upstream_sse && wire=="gemini"{finish_gemini_stream(&gemini,&pending)}else if upstream_sse {std::str::from_utf8(&raw).map_err(err).and_then(|s|protocol::collapse_sse(s,&wire,&model))}else{serde_json::from_slice::<Value>(&raw).map_err(err)};
          let upstream=match parsed{Ok(v)=>v,Err(e)=>{capture.record["error"]=json!(e);yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":e}}),&mut client_raw));return;}};
          if let Err(e)=protocol::validate_response(&upstream,&wire){capture.record["error"]=json!(e);yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":e}}),&mut client_raw));return;}
          let response=match wire.as_str(){"gemini"=>match gemini_outbound::response(&upstream,&context){Ok(value)=>value,Err(error)=>{yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":error}}),&mut client_raw));return;}},"chat-completions"=>protocol::chat_response(&upstream,&context),"anthropic-messages"=>protocol::messages_response(&upstream,&context),_=>upstream.clone()};
          let value=protocol::responses_message(&response);
          let full=value["content"].as_array().into_iter().flatten().filter(|v|v["type"]=="text").filter_map(|v|v["text"].as_str()).collect::<Vec<_>>().join("");
          if !full.starts_with(&sent){yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":"上游最终文本与流不一致"}}),&mut client_raw));return;}
          if !started{let mut start=value.clone();start["content"]=json!([]);start["stop_reason"]=Value::Null;yield Ok(frame("message_start",json!({"type":"message_start","message":start}),&mut client_raw));}
          if !full.is_empty(){if !text_open{yield Ok(frame("content_block_start",json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),&mut client_raw));}
    if full.len()>sent.len(){yield Ok(frame("content_block_delta",json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":&full[sent.len()..]}}),&mut client_raw));}yield Ok(frame("content_block_stop",json!({"type":"content_block_stop","index":0}),&mut client_raw));}
          let first_tool_index=usize::from(!full.is_empty());
          for (offset,item) in value["content"].as_array().into_iter().flatten().filter(|v|v["type"]=="tool_use").enumerate(){
              let index=first_tool_index+offset;
              let mut start=item.clone();start["input"]=json!({});
              yield Ok(frame("content_block_start",json!({"type":"content_block_start","index":index,"content_block":start}),&mut client_raw));
              yield Ok(frame("content_block_delta",json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":item["input"].to_string()}}),&mut client_raw));
              yield Ok(frame("content_block_stop",json!({"type":"content_block_stop","index":index}),&mut client_raw));
          }
          if wire=="gemini" {
              if *cancel.borrow(){yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":stopped}}),&mut client_raw));return;}
              let scoped=gemini_continuation::scoped_session(text(&capture.record,"source"),"anthropic-messages",&session);
              let saved=gemini_outbound::signature_records(&upstream,&response).and_then(|records|gemini_continuation::save(&root,&provider,&scoped,text(&body,"model"),&body,&response,&records));
              if let Err(error)=saved{yield Ok(frame("error",json!({"type":"error","error":{"type":"api_error","message":error}}),&mut client_raw));return;}
          }
          capture.record["response"]["body"]=value.clone();
          yield Ok(frame("message_delta",json!({"type":"message_delta","delta":{"stop_reason":value["stop_reason"],"stop_sequence":null},"usage":value["usage"]}),&mut client_raw));
          yield Ok(frame("message_stop",json!({"type":"message_stop"}),&mut client_raw));
          capture.record["clientRawBody"]=json!(String::from_utf8_lossy(&client_raw));capture.finish(Some(if wire=="gemini"{gemini_outbound::sanitize(&upstream)}else{upstream}));
       };
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .body(Body::from_stream(stream))
        .unwrap()
}

struct ResponseEvents {
    wire: String,
    id: String,
    sequence: usize,
    slots: Vec<(String, Value, String)>,
    tools: std::collections::BTreeMap<usize, Value>,
}
impl ResponseEvents {
    fn emit(&mut self, event: &str, mut value: Value, raw: &mut Vec<u8>) -> axum::body::Bytes {
        value["type"] = json!(event);
        value["sequence_number"] = json!(self.sequence);
        self.sequence += 1;
        frame(event, value, raw)
    }
    fn slot(
        &mut self,
        key: &str,
        item: Value,
        raw: &mut Vec<u8>,
        events: &mut Vec<axum::body::Bytes>,
    ) -> usize {
        if let Some(i) = self.slots.iter().position(|(k, _, _)| k == key) {
            return i;
        }
        let i = self.slots.len();
        self.slots.push((key.into(), item.clone(), String::new()));
        events.push(self.emit(
            "response.output_item.added",
            json!({"output_index":i,"item":item}),
            raw,
        ));
        i
    }
    fn visible(&mut self, thought: bool, text: &str, raw: &mut Vec<u8>) -> Vec<axum::body::Bytes> {
        let mut events = vec![];
        if text.is_empty() {
            return events;
        }
        let key = if thought { "reasoning" } else { "text" };
        let exists = self.slots.iter().any(|(k, _, _)| k == key);
        let id = format!("{}_{}", if thought { "rs" } else { "msg" }, self.id);
        let mut item = if thought {
            json!({"id":id,"type":"reasoning","summary":[]})
        } else {
            json!({"id":id,"type":"message","role":"assistant","status":"in_progress","content":[]})
        };
        protocol::finish_converted_item(&mut item, &self.wire);
        let id = item["id"].clone();
        let i = self.slot(key, item, raw, &mut events);
        if !exists {
            events.push(self.emit(if thought{"response.reasoning_summary_part.added"}else{"response.content_part.added"},if thought{json!({"item_id":id,"output_index":i,"summary_index":0,"part":{"type":"summary_text","text":""}})}else{json!({"item_id":id,"output_index":i,"content_index":0,"part":{"type":"output_text","text":"","annotations":[]}})},raw));
        }
        self.slots[i].2.push_str(text);
        events.push(self.emit(
            if thought {
                "response.reasoning_summary_text.delta"
            } else {
                "response.output_text.delta"
            },
            if thought {
                json!({"item_id":id,"output_index":i,"summary_index":0,"delta":text})
            } else {
                json!({"item_id":id,"output_index":i,"content_index":0,"delta":text})
            },
            raw,
        ));
        events
    }
    fn tool(
        &mut self,
        index: usize,
        id: &str,
        name: &str,
        args: &str,
        context: &protocol::ToolContext,
        raw: &mut Vec<u8>,
    ) -> Vec<axum::body::Bytes> {
        let state = self
            .tools
            .entry(index)
            .or_insert(json!({"id":"","name":"","arguments":""}));
        state["id"] = json!(protocol::append_tool_id(text(state, "id"), id));
        for (key, part) in [("name", name), ("arguments", args)] {
            state[key] = json!(format!("{}{}", text(state, key), part));
        }
        let state = state.clone();
        let name = text(&state, "name");
        let Some(spec) = context.spec(name) else {
            return vec![];
        };
        if text(&state, "id").is_empty() {
            return vec![];
        }
        // Search arguments are an object in Responses, not string deltas.
        // Restore the client search call once the upstream call is complete.
        if spec["type"] == "tool_search" {
            return vec![];
        }
        let key = format!("tool:{index}");
        let exists = self.slots.iter().any(|(k, _, _)| k == &key);
        let custom = spec["type"] == "custom";
        let id = format!(
            "{}_{}",
            if custom { "ctc" } else { "fc" },
            text(&state, "id")
        );
        let mut item = json!({"id":id,"type":if custom{"custom_tool_call"}else{"function_call"},"status":"in_progress","call_id":state["id"],"name":spec["name"]});
        if spec["namespace"].as_str().is_some_and(|n| !n.is_empty()) {
            item["namespace"] = spec["namespace"].clone();
        }
        item[if custom { "input" } else { "arguments" }] = json!("");
        let mut events = vec![];
        let i = self.slot(&key, item, raw, &mut events);
        if !custom {
            let fragment = if exists {
                args
            } else {
                text(&state, "arguments")
            };
            self.slots[i].2.push_str(fragment);
            if !fragment.is_empty() {
                events.push(self.emit(
                    "response.function_call_arguments.delta",
                    json!({"item_id":id,"output_index":i,"delta":fragment}),
                    raw,
                ));
            }
        }
        events
    }
}
pub(super) struct ResponseContext {
    pub tools: protocol::ToolContext,
    pub provider: Provider,
    pub root: PathBuf,
    pub session: String,
}
pub(super) fn responses(
    response: reqwest::Response,
    mut capture: storage::Capture,
    response_context: ResponseContext,
    body: Value,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Response {
    let ResponseContext {
        tools: context,
        provider,
        root,
        session,
    } = response_context;
    let wire = capture.wire.clone();
    let sse = response
        .headers()
        .get("content-type")
        .and_then(|s| s.to_str().ok())
        .is_some_and(|s| s.contains("text/event-stream"));
    let stopped = client_messages::trace_stopped(&client_messages::language(&capture.store));
    let stream = async_stream::stream! {
        let mut client_raw=vec![];let mut events=ResponseEvents{wire:wire.clone(),id:format!("resp_{}",text(&capture.record,"id")),sequence:0,slots:vec![],tools:Default::default()};
        let initial=json!({"id":events.id,"object":"response","model":body["model"],"status":"in_progress","output":[],"error":null});
        yield Ok::<_,std::io::Error>(events.emit("response.created",json!({"response":initial}),&mut client_raw));
        yield Ok(events.emit("response.in_progress",json!({"response":initial}),&mut client_raw));
        let mut upstream=response.bytes_stream();let mut raw=vec![];let mut pending=vec![];let mut gemini=gemini_outbound::Stream::for_context(&context);let mut gemini_tool_indices=std::collections::BTreeSet::new();
        loop {
            let next=tokio::select!{_ = cancel.changed()=>{capture.record["error"]=json!(stopped);yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"gateway_stopped","message":stopped}}}),&mut client_raw));return;},next=upstream_wait::next(&mut upstream)=>next};
            let Some(next)=next else{break};let bytes=match next{Ok(b)=>b,Err(error)=>{capture.record["error"]=json!(error.to_string());yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"upstream_stream_error","message":error.to_string()}}}),&mut client_raw));return;}};
            if raw.len()+bytes.len()>32*1024*1024{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"response_too_large","message":"转换响应超过上限"}}}),&mut client_raw));return;}
            if wire!="gemini"{capture.chunk(&bytes);}raw.extend_from_slice(&bytes);if !sse{continue;}pending.extend_from_slice(&bytes);
            while let Some(block)=next_sse_block(&mut pending) {
                let Ok(block)=std::str::from_utf8(&block) else{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"invalid_stream","message":"上游流编码无效"}}}),&mut client_raw));return;};
                let data=block.lines().filter_map(|l|l.strip_prefix("data:").map(str::trim_start)).collect::<Vec<_>>().join("\n");
                let value=match sse_json(&wire,&data){Ok(Some(value))=>value,Ok(None)=>continue,Err(error)=>{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"invalid_gemini_stream","message":error}}}),&mut client_raw));return;}};
                if value["type"]=="error" || value["error"].is_object(){yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"upstream_error","message":"上游返回错误，任务未完成"}}}),&mut client_raw));return;}
                let value=if wire=="gemini"{match gemini.push(&value){Ok(value)=>value,Err(error)=>{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"invalid_gemini_stream","message":error}}}),&mut client_raw));return;}}}else{value};
                if wire=="gemini"{if let Err(error)=check_gemini_parallel_tools(&context,&mut gemini_tool_indices,&value){yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"parallel_tool_contract","message":error}}}),&mut client_raw));return;}}
                if wire=="chat-completions" || wire=="gemini" {
                    for event in events.visible(false,text(&value["choices"][0]["delta"],"content"),&mut client_raw){yield Ok(event);}
                    for event in events.visible(true,text(&value["choices"][0]["delta"],"reasoning_content"),&mut client_raw){yield Ok(event);}
                    for call in value["choices"][0]["delta"]["tool_calls"].as_array().into_iter().flatten(){for event in events.tool(call["index"].as_u64().unwrap_or(0)as usize,text(call,"id"),text(&call["function"],"name"),text(&call["function"],"arguments"),&context,&mut client_raw){yield Ok(event);}}
                } else if value["type"]=="content_block_delta" {
                    if value["delta"]["type"]=="text_delta" {for event in events.visible(false,text(&value["delta"],"text"),&mut client_raw){yield Ok(event);}}
                    if value["delta"]["type"]=="thinking_delta" {for event in events.visible(true,text(&value["delta"],"thinking"),&mut client_raw){yield Ok(event);}}
                    if value["delta"]["type"]=="input_json_delta" {for event in events.tool(value["index"].as_u64().unwrap_or(0)as usize,"","",text(&value["delta"],"partial_json"),&context,&mut client_raw){yield Ok(event);}}
                } else if value["type"]=="content_block_start" && value["content_block"]["type"]=="tool_use" {
                    let part=&value["content_block"];let arguments=if part["input"].as_object().is_some_and(|o|!o.is_empty()){part["input"].to_string()}else{String::new()};
                    for event in events.tool(value["index"].as_u64().unwrap_or(0)as usize,text(part,"id"),text(part,"name"),&arguments,&context,&mut client_raw){yield Ok(event);}
                }
            }
        }
        let parsed=if sse && wire=="gemini"{finish_gemini_stream(&gemini,&pending)}else if sse{std::str::from_utf8(&raw).map_err(err).and_then(|s|protocol::collapse_sse(s,&wire,text(&body,"model")))}else{serde_json::from_slice::<Value>(&raw).map_err(err)};
        let upstream=match parsed{Ok(v)=>v,Err(e)=>{let failed=json!({"id":events.id,"status":"failed","error":{"type":"incomplete_stream","message":e}});capture.record["error"]=json!(e);capture.record["response"]["body"]=failed.clone();yield Ok(events.emit("response.failed",json!({"response":failed}),&mut client_raw));capture.record["clientRawBody"]=json!(String::from_utf8_lossy(&client_raw));capture.finish(None);return;}};
        if let Err(e)=protocol::validate_response(&upstream,&wire){let error_type=if protocol::refusal_trace_error(&upstream,&wire).is_some(){"upstream_refusal"}else{"invalid_response"};let failed=json!({"id":events.id,"status":"failed","error":{"type":error_type,"message":e}});capture.record["error"]=json!(e);capture.record["response"]["body"]=failed.clone();yield Ok(events.emit("response.failed",json!({"response":failed}),&mut client_raw));capture.record["clientRawBody"]=json!(String::from_utf8_lossy(&client_raw));capture.finish(Some(if wire=="gemini"{gemini_outbound::sanitize(&upstream)}else{upstream}));return;}
        let mut value=if wire=="gemini"{match gemini_outbound::response(&upstream,&context){Ok(value)=>value,Err(error)=>{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"invalid_gemini_response","message":error}}}),&mut client_raw));return;}}}else if wire=="chat-completions"{protocol::chat_response(&upstream,&context)}else{protocol::messages_response(&upstream,&context)};value["id"]=json!(events.id);
        let mut ordered=vec![];let mut final_items=value["output"].as_array().cloned().unwrap_or_default();
        for (key,start,sent) in events.slots.clone() {
            let pos=final_items.iter().position(|item|if key=="text"{item["type"]=="message"}else if key=="reasoning"{item["type"]=="reasoning"}else{item["call_id"]==start["call_id"]});
            let Some(pos)=pos else{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"inconsistent_stream","message":"上游流与最终回复不一致"}}}),&mut client_raw));return;};
            let mut item=final_items.remove(pos);item["id"]=start["id"].clone();let index=ordered.len();
            if let Err(error)=reconcile_tool_arguments(&mut item,&sent){yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"inconsistent_stream","message":error}}}),&mut client_raw));return;}
            let full=if key=="text"{text(&item["content"][0],"text")}else if key=="reasoning"{text(&item["summary"][0],"text")}else{text(&item,"arguments")};
            if !full.starts_with(&sent){yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"inconsistent_stream","message":"上游增量与最终回复不一致"}}}),&mut client_raw));return;}
            if key=="text" || key=="reasoning" {
                if full.len()>sent.len(){yield Ok(events.emit(if key=="text"{"response.output_text.delta"}else{"response.reasoning_summary_text.delta"},json!({"item_id":item["id"],"output_index":index,"content_index":0,"summary_index":0,"delta":&full[sent.len()..]}),&mut client_raw));}
                yield Ok(events.emit(if key=="text"{"response.output_text.done"}else{"response.reasoning_summary_text.done"},json!({"item_id":item["id"],"output_index":index,"content_index":0,"summary_index":0,"text":full}),&mut client_raw));
                yield Ok(events.emit(if key=="text"{"response.content_part.done"}else{"response.reasoning_summary_part.done"},json!({"item_id":item["id"],"output_index":index,"content_index":0,"summary_index":0,"part":if key=="text"{item["content"][0].clone()}else{item["summary"][0].clone()}}),&mut client_raw));
            } else {
                let custom=item["type"]=="custom_tool_call";
                if custom {yield Ok(events.emit("response.custom_tool_call_input.delta",json!({"item_id":item["id"],"output_index":index,"delta":item["input"]}),&mut client_raw));}
                else if full.len()>sent.len(){yield Ok(events.emit("response.function_call_arguments.delta",json!({"item_id":item["id"],"output_index":index,"delta":&full[sent.len()..]}),&mut client_raw));}
                yield Ok(events.emit(if custom{"response.custom_tool_call_input.done"}else{"response.function_call_arguments.done"},json!({"item_id":item["id"],"output_index":index,"arguments":item["arguments"],"input":item["input"]}),&mut client_raw));
            }
            protocol::finish_converted_item(&mut item,&wire);
            yield Ok(events.emit("response.output_item.done",json!({"output_index":index,"item":item}),&mut client_raw));ordered.push(item);
        }
        // A non-streaming upstream or tool without a declared name can arrive only at completion.
        for mut item in final_items {
            protocol::finish_converted_item(&mut item,&wire);
            let index=ordered.len();let mut start=item.clone();
            start["status"]=json!("in_progress");
            match text(&item,"type") { "message"=>start["content"]=json!([]),"reasoning"=>start["summary"]=json!([]),"function_call"=>start["arguments"]=json!(""),"custom_tool_call"=>start["input"]=json!(""),"tool_search_call"=>start["arguments"]=json!({}),_=>{} }
            yield Ok(events.emit("response.output_item.added",json!({"output_index":index,"item":start}),&mut client_raw));
            let thought=item["type"]=="reasoning";
            if item["type"]=="message" || thought {
                let parts=if thought{&item["summary"]}else{&item["content"]};
                for (part_index,part) in parts.as_array().into_iter().flatten().enumerate() {
                    let mut empty=part.clone();empty["text"]=json!("");
                    let base=json!({"item_id":start["id"],"output_index":index,"content_index":part_index,"summary_index":part_index});
                    let mut added=base.clone();added["part"]=empty;
                    yield Ok(events.emit(if thought{"response.reasoning_summary_part.added"}else{"response.content_part.added"},added,&mut client_raw));
                    let mut delta=base.clone();delta["delta"]=part["text"].clone();
                    yield Ok(events.emit(if thought{"response.reasoning_summary_text.delta"}else{"response.output_text.delta"},delta,&mut client_raw));
                    let mut done=base.clone();done["text"]=part["text"].clone();
                    yield Ok(events.emit(if thought{"response.reasoning_summary_text.done"}else{"response.output_text.done"},done,&mut client_raw));
                    let mut done=base;done["part"]=part.clone();
                    yield Ok(events.emit(if thought{"response.reasoning_summary_part.done"}else{"response.content_part.done"},done,&mut client_raw));
                }
            } else if item["type"]=="function_call" || item["type"]=="custom_tool_call" {
                let custom=item["type"]=="custom_tool_call";let field=if custom{"input"}else{"arguments"};
                yield Ok(events.emit(if custom{"response.custom_tool_call_input.delta"}else{"response.function_call_arguments.delta"},json!({"item_id":item["id"],"output_index":index,"delta":item[field]}),&mut client_raw));
                let mut done=json!({"item_id":item["id"],"output_index":index});done[field]=item[field].clone();
                yield Ok(events.emit(if custom{"response.custom_tool_call_input.done"}else{"response.function_call_arguments.done"},done,&mut client_raw));
            }
            protocol::finish_converted_item(&mut item,&wire);
            yield Ok(events.emit("response.output_item.done",json!({"output_index":index,"item":item}),&mut client_raw));ordered.push(item);
        }
        value["output"]=json!(ordered);
        if wire=="gemini" {
            if *cancel.borrow(){yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"gateway_stopped","message":stopped}}}),&mut client_raw));return;}
            let saved=gemini_outbound::signature_records(&upstream,&value).and_then(|records|gemini_continuation::save_history(&root,&provider,(text(&capture.record,"source"),"responses",&session),text(&body,"model"),&body,&value,&records));
            if let Err(error)=saved{yield Ok(events.emit("response.failed",json!({"response":{"id":events.id,"status":"failed","error":{"type":"continuation_state_error","message":error}}}),&mut client_raw));return;}
        }
        capture.record["response"]["body"]=value.clone();
        if let Err(e)=continuation::save(&root,&provider,&session,&body,&value,text(&capture.record["request"],"clientModel")){capture.record["contextChanges"]["cacheWarning"]=json!(e);}
        yield Ok(events.emit(if value["status"]=="completed"{"response.completed"}else{"response.incomplete"},json!({"response":value}),&mut client_raw));
        capture.record["clientRawBody"]=json!(String::from_utf8_lossy(&client_raw));capture.finish(Some(if wire=="gemini"{gemini_outbound::sanitize(&upstream)}else{upstream}));
    };
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache")
        .body(Body::from_stream(stream))
        .unwrap()
}

#[cfg(test)]
mod argument_tests {
    use super::*;
    #[test]
    fn gemini_bad_json_cannot_be_skipped_before_a_valid_terminal() {
        let stop = json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"done"}]},"finishReason":"STOP"}]}).to_string();
        let parse = |frames: &[&str]| -> Result<Value> {
            let mut stream = gemini_outbound::Stream::default();
            for frame in frames {
                if let Some(value) = sse_json("gemini", frame)? {
                    stream.push(&value)?;
                }
            }
            stream.finish()
        };
        assert!(parse(&["{broken-json", &stop]).is_err());
        assert!(parse(&["", "  ", "[DONE]", &stop]).is_ok());
        assert!(sse_json("chat-completions", "{broken-json")
            .unwrap()
            .is_none());
        let mut comments = b": keepalive\n\n".to_vec();
        let frame = next_sse_block(&mut comments).unwrap();
        let data = std::str::from_utf8(&frame)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(sse_json("gemini", &data).unwrap().is_none());
    }
    #[test]
    fn gemini_stream_keeps_generated_call_ids_and_rejects_partial_tail() {
        let mut stream = gemini_outbound::Stream::default();
        let delta = stream.push(&json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"id":1}}}]},"finishReason":"STOP"}]})).unwrap();
        let upstream = finish_gemini_stream(&stream, b": keepalive").unwrap();
        let response =
            gemini_outbound::response(&upstream, &protocol::ToolContext::default()).unwrap();
        assert_eq!(
            response["output"][0]["call_id"],
            delta["choices"][0]["delta"]["tool_calls"][0]["id"]
        );
        assert!(finish_gemini_stream(&stream, b"data: {\"candidates\":").is_err());
    }
    #[test]
    fn sse_frames_preserve_split_utf8_and_mixed_delimiter_order() {
        let first = "data: {\"text\":\"你好\"}\r\n\r\n".as_bytes();
        let split = first.iter().position(|byte| *byte >= 0x80).unwrap() + 1;
        let mut pending = first[..split].to_vec();
        assert!(next_sse_block(&mut pending).is_none());
        pending.extend_from_slice(&first[split..]);
        pending.extend_from_slice(b"data: {\"last\":true}\n\n");
        assert_eq!(next_sse_block(&mut pending).unwrap(), first);
        assert_eq!(
            next_sse_block(&mut pending).unwrap(),
            b"data: {\"last\":true}\n\n"
        );
        assert!(pending.is_empty());
    }
    #[test]
    fn single_tool_contract_rejects_second_index_before_tool_events() {
        let mut context = protocol::ToolContext::default();
        context.gemini_single_tool = true;
        let mut seen = std::collections::BTreeSet::new();
        let first = json!({"choices":[{"delta":{"tool_calls":[{"index":0}]}}]});
        check_gemini_parallel_tools(&context, &mut seen, &first).unwrap();
        check_gemini_parallel_tools(&context, &mut seen, &first).unwrap();
        let second = json!({"choices":[{"delta":{"tool_calls":[{"index":1}]}}]});
        assert!(check_gemini_parallel_tools(&context, &mut seen, &second).is_err());
        context.gemini_single_tool = false;
        check_gemini_parallel_tools(&context, &mut seen, &second).unwrap();
    }
    #[test]
    fn semantic_tool_equality_preserves_emitted_bytes_but_rejects_changed_values() {
        let raw = "{\"z\":1, \"a\":\"value\"}";
        let mut item = json!({"type":"function_call","arguments":"{\"a\":\"value\",\"z\":1}"});
        reconcile_tool_arguments(&mut item, raw).unwrap();
        assert_eq!(item["arguments"], raw);
        let mut changed = json!({"type":"function_call","arguments":"{\"a\":\"changed\",\"z\":1}"});
        assert!(reconcile_tool_arguments(&mut changed, raw).is_err());
        assert!(reconcile_tool_arguments(&mut changed, "invalid json").is_err());
    }

    #[tokio::test]
    async fn anthropic_refusal_stream_emits_response_failed_and_preserves_trace_stop_details() {
        use axum::routing::get;

        let sse_body = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_refusal_demo\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5-5\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"stop_details\":null,\"usage\":{\"input_tokens\":100,\"output_tokens\":0}}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\",\"stop_sequence\":null,\"stop_details\":{\"type\":\"refusal\",\"category\":\"reasoning_extraction\",\"explanation\":\"This request was blocked as it seems to violate Anthropic's Terms of Service restrictions.\"}},\"usage\":{\"output_tokens\":0}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let app = axum::Router::new().route(
            "/anthropic/v1/messages",
            get(move || async move {
                Response::builder()
                    .status(200)
                    .header("content-type", "text/event-stream")
                    .body(Body::from(sse_body))
                    .unwrap()
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let temp_root = std::env::temp_dir().join(format!(
            "xwx-refusal-live-test-{}-{}",
            std::process::id(),
            millis()
        ));
        let trace_dir = temp_root.join("traces");
        fs::create_dir_all(&trace_dir).unwrap();
        let store =
            storage::TraceStore::open(trace_dir.clone(), 10 * 1024 * 1024, false, &temp_root)
                .unwrap();
        let capture = storage::Capture {
            _detail_lease: None,
            store: store.clone(),
            record: json!({
                "id": "trace-refusal-live-1",
                "startedAtMs": millis() as u64,
                "source": "codex",
                "session": "sess-refusal-1",
                "provider": {"id": "relay"},
                "request": {"method": "POST", "model": "claude-opus-5-5", "clientModel": "claude-opus-5-5"},
                "upstream": {"statusCode": 200},
                "response": {"statusCode": 200},
                "contextChanges": {},
                "error": null
            }),
            wire: "anthropic-messages".into(),
            key: "codex::sess-refusal-1".into(),
            raw: vec![],
            chunk_receipts: vec![],
            overflow: false,
            done: false,
            client_evidence: None,
        };
        let upstream_resp = reqwest::Client::new()
            .get(format!("http://{addr}/anthropic/v1/messages"))
            .send()
            .await
            .unwrap();
        let (_tx, cancel) = tokio::sync::watch::channel(false);
        let out = responses(
            upstream_resp,
            capture,
            ResponseContext {
                tools: protocol::ToolContext::default(),
                provider: Provider::default(),
                root: temp_root.clone(),
                session: "sess-refusal-1".into(),
            },
            json!({"model": "claude-opus-5-5"}),
            cancel,
        );
        let collected = axum::body::to_bytes(out.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let client_sse = String::from_utf8(collected.to_vec()).unwrap();
        server.abort();

        assert!(
            client_sse.contains("event: response.failed"),
            "expected response.failed, got: {client_sse}"
        );
        assert!(
            !client_sse.contains("event: response.completed"),
            "must not emit response.completed on refusal: {client_sse}"
        );
        assert!(client_sse.contains("upstream_refusal"), "sse={client_sse}");
        assert!(
            client_sse.contains("reasoning_extraction"),
            "sse={client_sse}"
        );
        assert!(client_sse.contains("Terms of Service"), "sse={client_sse}");

        // Verify Trace persisted both error and full upstream.body.stop_details.
        let mut trace_files = vec![];
        for entry in fs::read_dir(&trace_dir).unwrap().flatten() {
            if entry.path().extension().and_then(|s| s.to_str()) == Some("jsonl") {
                trace_files.push(entry.path());
            }
        }
        assert_eq!(trace_files.len(), 1, "expected one session jsonl");
        let line = fs::read_to_string(&trace_files[0]).unwrap();
        let saved: Value = serde_json::from_str(line.lines().next().unwrap()).unwrap();
        assert!(
            text(&saved, "error").contains("reasoning_extraction"),
            "saved error={}",
            saved["error"]
        );
        assert_eq!(
            saved["upstream"]["body"]["stop_details"]["category"],
            "reasoning_extraction"
        );
        assert!(
            text(&saved["upstream"]["body"]["stop_details"], "explanation")
                .contains("Terms of Service")
        );
        assert_eq!(saved["response"]["body"]["status"], "failed");

        let _ = fs::remove_dir_all(&temp_root);
    }
}
