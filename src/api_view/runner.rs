use super::*;

impl ApiView {
    // ------------------------------------------------------------ the runner

    pub(super) fn run_collection(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.clone();
        let (_, env, global) = self.envs();
        let Body_::Runner(t) = &mut self.body else { return };
        if t.running.is_some() {
            t.running = None;
            cx.notify();
            return;
        }
        let Some(coll) = find_coll(&roots, &t.coll.id) else { return };
        t.coll = coll.clone();
        let Some(folder) = coll.root.find(&t.folder) else { return };
        let ids: Vec<String> = folder.all_requests().into_iter().filter(|id| !t.skip.contains(id)).collect();
        let iterations: usize = t.iterations.read(cx).text().trim().parse().unwrap_or(1).clamp(1, 1000);
        let delay: u64 = t.delay.read(cx).text().trim().parse().unwrap_or(0);
        let data_path = t.data.read(cx).text().trim().to_string();
        let data = match read_data(&data_path) {
            Ok(d) => d,
            Err(e) => {
                self.status = Some(Err(e));
                cx.notify();
                return;
            }
        };
        let runs = if data.is_empty() { iterations } else { data.len() };
        t.rows.clear();
        t.started = Some(Instant::now());
        t.took = None;
        let env_id = env.as_ref().map(|e| e.id.clone());
        let stop_on_failure = t.stop_on_failure;
        let env_name = env.as_ref().map(|e| e.name.clone());
        t.running = Some(cx.spawn(async move |this, cx| {
            'runs: for it in 0..runs {
                for id in &ids {
                    let Some(req) = api::load_request(&coll, id) else { continue };
                    // Each request sees what the ones before it kept.
                    let (env, global, coll_now) = {
                        let all = api::environments(&roots);
                        (env_id.as_ref().and_then(|i| all.iter().find(|e| &e.id == i).cloned()), all.iter().find(|e| e.global).cloned().or(global.clone()), find_coll(&roots, &coll.id))
                    };
                    let extra = data.get(it).cloned().unwrap_or_default();
                    let plan = run::Plan { req: req.clone(), coll: coll_now, env, global, extra, skip_pre_requests: false };
                    let done = crate::db::engine::runtime().spawn(run::execute(plan)).await.unwrap_or_default();
                    let changes = done.var_changes.clone();
                    let (roots2, env2, cid) = (roots.clone(), env_id.clone(), coll.id.clone());
                    cx.background_executor()
                        .spawn(async move {
                            let mut c = find_coll(&roots2, &cid);
                            run::keep_changes(&changes, &roots2, env2.as_deref(), c.as_mut())
                        })
                        .await;
                    let mut row = RunRow {
                        name: if runs > 1 { format!("{} (#{})", req.name, it + 1) } else { req.name.clone() },
                        method: req.method.clone(),
                        status: done.resp.as_ref().map(|r| r.status),
                        ms: done.resp.as_ref().map(|r| r.ms).unwrap_or(0),
                        passed: done.tests.iter().filter(|x| x.pass).count(),
                        failed: done.tests.iter().filter(|x| !x.pass).map(|x| format!("{}: {}", x.name, x.detail)).collect(),
                        error: done.error.clone(),
                        visit: None,
                    };
                    let failed = row.is_failure();
                    if failed {
                        // Only the failures are kept: a long run shouldn't fill history.
                        let visit = api::Visit { id: api::new_id(), at: api::now_secs(), status: row.status.unwrap_or(0), ms: row.ms, size: done.resp.as_ref().map(|r| r.size).unwrap_or(0), request: req.clone(), req_id: req.id.clone(), coll: Some(coll.id.clone()), detail: false };
                        let detail = history_detail(&done, env_name.clone());
                        row.visit = Some(visit.id.clone());
                        api::add_history_with(&visit, Some(&detail));
                    }
                    drop(done);
                    let going = this.update(cx, |v, cx| {
                        let Body_::Runner(t) = &mut v.body else { return false };
                        t.rows.push(row);
                        cx.notify();
                        t.running.is_some()
                    });
                    if !matches!(going, Ok(true)) {
                        return;
                    }
                    if failed && stop_on_failure {
                        break 'runs;
                    }
                    if delay > 0 {
                        cx.background_executor().timer(std::time::Duration::from_millis(delay)).await;
                    }
                }
            }
            this.update(cx, |v, cx| {
                if let Body_::Runner(t) = &mut v.body {
                    t.running = None;
                    t.took = t.started.map(|s| s.elapsed().as_millis() as u64);
                }
                cx.emit(WsRequest::Api(ApiRequest::Changed));
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

impl RunRow {
    /// The request had no answer, an error status, or a check that failed.
    pub(super) fn is_failure(&self) -> bool {
        self.error.is_some() || !self.failed.is_empty() || self.status.is_none_or(|s| s >= 400)
    }
}

/// All of a send, for history: what went out (tokens kept short) and what came back.
pub(super) fn history_detail(done: &run::Done, env_name: Option<String>) -> api::VisitDetail {
    let mut det = api::VisitDetail { env: env_name, vars: done.vars_used.clone(), missing: done.missing.clone(), error: done.error.clone(), logs: done.logs.clone(), tests: done.tests.iter().map(|o| (o.name.clone(), o.pass, o.detail.clone())).collect(), ..Default::default() };
    if let Some(rd) = &done.ready {
        det.sent_method = rd.method.clone();
        det.sent_url = rd.url.clone();
        det.sent_headers = rd.headers.clone();
    }
    if let Some(r) = &done.resp {
        det.sent_method = r.sent.method.clone();
        det.sent_url = r.sent.url.clone();
        det.sent_headers = r.sent.headers.clone();
        det.sent_body = r.sent.body.chars().take(api::HISTORY_BODY_MAX).collect();
        (det.status, det.reason, det.version, det.headers) = (r.status, r.reason.clone(), r.version.clone(), r.headers.clone());
        (det.size, det.ms, det.ttfb_ms, det.redirects) = (r.size, r.ms, r.ttfb_ms, r.redirects.clone());
        let bytes = &r.body[..r.body.len().min(api::HISTORY_BODY_MAX)];
        det.truncated = (bytes.len() as u64) < r.size;
        match std::str::from_utf8(bytes) {
            Ok(text) => det.body = text.to_string(),
            // Cut inside a character: the text up to it.
            Err(e) if e.error_len().is_none() => det.body = String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
            Err(_) => {
                det.body = send::base64(bytes);
                det.body_b64 = true;
            }
        }
    }
    // Tokens stay out of the file: the start of an Authorization header is enough to tell.
    for (k, v) in det.sent_headers.iter_mut() {
        if (k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("proxy-authorization")) && v.chars().count() > 16 {
            *v = format!("{}…", v.chars().take(12).collect::<String>());
        }
    }
    det
}

/// A runner data file: CSV (a header row) or JSON (an array of objects).
pub(super) fn read_data(path: &str) -> Result<Vec<HashMap<String, String>>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    if path.to_lowercase().ends_with(".json") || text.trim_start().starts_with('[') {
        let v: Vec<serde_json::Map<String, serde_json::Value>> = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        return Ok(v.into_iter().map(|o| o.into_iter().map(|(k, v)| (k, v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect()).collect());
    }
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let head: Vec<String> = lines.next().map(csv_fields).unwrap_or_default();
    Ok(lines.map(|l| head.iter().cloned().zip(csv_fields(l)).collect()).collect())
}

pub(super) fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}
