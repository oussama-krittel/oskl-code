//! gRPC requests: the services come from a `.proto` file (parsed here, with its import folders)
//! or from the server itself (reflection); the message is JSON, turned into protobuf through
//! the message's descriptor; the call is HTTP/2 with gRPC's five-byte framing, on the same
//! runtime as the other live requests. Unary calls and server streaming; client and
//! bidirectional streaming aren't supported.
//!
//! In a `.bru` file it is Bruno's own `grpc` block (see `bru`): `url`, `method` (as
//! "/pkg.Service/Method"), `methodType`, `protoPath`, the message in `body:grpc`, the metadata
//! in `headers`. TLS is the address's scheme: `grpcs://` (or `https://`), else plain.

use super::send::Ready;
use super::ws::{Event, Live};
use super::{Auth, Body};
use anyhow::{Result, anyhow, bail};
use futures::channel::mpsc;
use prost::Message as _;
use prost_reflect::prost_types::FileDescriptorProto;
use prost_reflect::{DescriptorPool, DynamicMessage, FieldDescriptor, Kind as Pk, MessageDescriptor, MethodDescriptor, SerializeOptions};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a gRPC request says besides its address, message and metadata.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Grpc {
    /// The `.proto` file; empty: ask the server (reflection).
    pub proto: String,
    /// Folders its `import`s are looked for in, besides its own.
    pub imports: Vec<String>,
    /// "/pkg.Service/Method"; empty: not picked yet.
    pub method: String,
    /// Bruno's `methodType`: unary, server-streaming, client-streaming, bidi-streaming.
    pub method_type: String,
}

/// A method to pick: "/pkg.Service/Method" and what kind of call it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub path: String,
    pub client_stream: bool,
    pub server_stream: bool,
}

impl Method {
    /// Bruno's `methodType`.
    pub fn kind(&self) -> &'static str {
        method_type(self.client_stream, self.server_stream)
    }
}

pub fn method_type(client: bool, server: bool) -> &'static str {
    match (client, server) {
        (false, false) => "unary",
        (false, true) => "server-streaming",
        (true, false) => "client-streaming",
        (true, true) => "bidi-streaming",
    }
}

/// Every method of every service, in file order.
pub fn methods(pool: &DescriptorPool) -> Vec<Method> {
    pool.services().flat_map(|s| s.methods().map(|m| Method { path: format!("/{}/{}", s.full_name(), m.name()), client_stream: m.is_client_streaming(), server_stream: m.is_server_streaming() }).collect::<Vec<_>>()).collect()
}

fn find_method(pool: &DescriptorPool, path: &str) -> Result<MethodDescriptor> {
    let (svc, name) = path.trim_start_matches('/').split_once('/').ok_or_else(|| anyhow!("Pick a method first."))?;
    let s = pool.get_service_by_name(svc).ok_or_else(|| anyhow!("There's no service {svc} here."))?;
    s.methods().find(|m| m.name() == name).ok_or_else(|| anyhow!("{svc} has no method {name}."))
}

// ---------------------------------------------------------------- .proto and JSON

/// A `.proto` file (and what it imports) as descriptors. `imports` and the file's own folder
/// are where `import "…"` is looked for.
pub fn load_proto(proto: &Path, imports: &[PathBuf]) -> Result<DescriptorPool> {
    let mut includes: Vec<PathBuf> = imports.to_vec();
    if let Some(dir) = proto.parent() {
        includes.push(dir.to_path_buf());
    }
    let mut c = protox::Compiler::new(includes).map_err(|e| anyhow!("{e}"))?;
    c.include_imports(true);
    c.open_file(proto).map_err(|e| anyhow!("{}: {e}", proto.display()))?;
    Ok(c.descriptor_pool())
}

/// The message as JSON, filled with what each field takes (the first member of a `oneof`
/// only), to start from.
pub fn template(d: &MessageDescriptor) -> String {
    serde_json::to_string_pretty(&template_of(d, 0)).unwrap_or_default()
}

fn template_of(d: &MessageDescriptor, depth: usize) -> serde_json::Value {
    use serde_json::{Value, json};
    let mut out = serde_json::Map::new();
    let mut oneofs = HashSet::new();
    for f in d.fields() {
        if let Some(o) = f.containing_oneof()
            && !o.is_synthetic()
            && !oneofs.insert(o.name().to_string())
        {
            continue;
        }
        let v = if f.is_map() {
            json!({})
        } else if f.is_list() {
            Value::Array(vec![field_template(&f, depth)])
        } else {
            field_template(&f, depth)
        };
        out.insert(f.json_name().to_string(), v);
    }
    Value::Object(out)
}

fn field_template(f: &FieldDescriptor, depth: usize) -> serde_json::Value {
    use serde_json::json;
    match f.kind() {
        Pk::String | Pk::Bytes => json!(""),
        Pk::Bool => json!(false),
        Pk::Double | Pk::Float => json!(0.0),
        Pk::Int64 | Pk::Sint64 | Pk::Sfixed64 | Pk::Uint64 | Pk::Fixed64 => json!("0"),
        Pk::Enum(e) => json!(e.values().next().map(|v| v.name().to_string()).unwrap_or_default()),
        Pk::Message(m) => match m.full_name() {
            "google.protobuf.Timestamp" => json!("1970-01-01T00:00:00Z"),
            "google.protobuf.Duration" => json!("0s"),
            "google.protobuf.FieldMask" => json!(""),
            "google.protobuf.Value" => serde_json::Value::Null,
            "google.protobuf.ListValue" => json!([]),
            n if n.starts_with("google.protobuf.") && m.get_field_by_name("value").is_some() && m.fields().len() == 1 => m.get_field_by_name("value").map(|f| field_template(&f, depth)).unwrap_or_default(),
            _ if depth >= 3 => json!({}),
            _ => template_of(&m, depth + 1),
        },
        _ => json!(0),
    }
}

/// The JSON template for what `method` takes.
pub fn template_for(pool: &DescriptorPool, method: &str) -> Result<String, String> {
    find_method(pool, method).map(|m| template(&m.input())).map_err(|e| e.to_string())
}

fn to_message(d: MessageDescriptor, json: &str) -> Result<DynamicMessage> {
    let text = if json.trim().is_empty() { "{}" } else { json };
    let mut de = serde_json::Deserializer::from_str(text);
    let m = DynamicMessage::deserialize(d.clone(), &mut de).map_err(|e| anyhow!("The message isn't valid for {}: {e}", d.name()))?;
    de.end().map_err(|e| anyhow!("The message isn't valid JSON: {e}"))?;
    Ok(m)
}

fn to_json(m: &DynamicMessage) -> String {
    let opts = SerializeOptions::new().skip_default_fields(false);
    m.serialize_with_options(serde_json::value::Serializer, &opts).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_default()
}

// ---------------------------------------------------------------- the wire

const MAX_MESSAGE: usize = 64 << 20;

/// Where to connect, from the address.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

impl Target {
    pub fn parse(url: &str) -> Result<Target> {
        let (scheme, rest) = url.split_once("://").unwrap_or(("grpc", url));
        let tls = matches!(scheme.to_ascii_lowercase().as_str(), "grpcs" | "https");
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let authority = authority.rsplit_once('@').map_or(authority, |a| a.1);
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !p.contains(']') => (h, Some(p)),
            _ => (authority, None),
        };
        let host = host.trim_matches(['[', ']']);
        if host.is_empty() {
            bail!("Type the server's address first, like localhost:50051.");
        }
        let port = match port {
            Some(p) => p.parse().map_err(|_| anyhow!("{p} isn't a port."))?,
            None if tls => 443,
            None => 80,
        };
        Ok(Target { host: host.into(), port, tls })
    }

    fn authority(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }
}

/// Does the address ask for TLS (`grpcs://` or `https://`)?
pub fn url_tls(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("grpcs://") || u.starts_with("https://")
}

/// The address with TLS on (`grpcs://`) or off (no scheme: plain).
pub fn set_tls(url: &str, tls: bool) -> String {
    let u = url.trim();
    let rest = u.split_once("://").filter(|(s, _)| !s.contains(['{', '/'])).map_or(u, |(_, r)| r);
    if tls { format!("grpcs://{rest}") } else { rest.to_string() }
}

/// A message with gRPC's prefix: not compressed, its length.
fn frame(m: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(m.len() + 5);
    out.push(0);
    out.extend_from_slice(&(m.len() as u32).to_be_bytes());
    out.extend_from_slice(m);
    out
}

type Sender = h2::client::SendRequest<prost_reflect::bytes::Bytes>;

async fn connect(t: &Target, verify_tls: bool) -> Result<Sender> {
    let tcp = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((t.host.as_str(), t.port)))
        .await
        .map_err(|_| anyhow!("{} didn't answer in 15 s.", t.authority()))?
        .map_err(|e| anyhow!("Can't connect to {}: {e}", t.authority()))?;
    tcp.set_nodelay(true).ok();
    if t.tls {
        let c = native_tls::TlsConnector::builder().request_alpns(&["h2"]).danger_accept_invalid_certs(!verify_tls).danger_accept_invalid_hostnames(!verify_tls).build()?;
        let tls = tokio_native_tls::TlsConnector::from(c).connect(&t.host, tcp).await.map_err(|e| anyhow!("TLS with {} failed: {e}. If the server has no TLS, use grpc:// in the address.", t.authority()))?;
        let (send, conn) = h2::client::handshake(tls).await.map_err(|e| anyhow!("{e}"))?;
        tokio::spawn(async move {
            conn.await.ok();
        });
        Ok(send)
    } else {
        let (send, conn) = h2::client::handshake(tcp).await.map_err(|e| anyhow!("{} doesn't speak HTTP/2 (is it a gRPC server, and does it need TLS? use grpcs://): {e}", t.authority()))?;
        tokio::spawn(async move {
            conn.await.ok();
        });
        Ok(send)
    }
}

/// A call in progress: the reply's head, and its body read message by message.
struct Reply {
    head: http::response::Parts,
    body: h2::RecvStream,
    buf: Vec<u8>,
}

async fn open(send: &Sender, t: &Target, path: &str, metadata: &[(String, String)], messages: &[Vec<u8>]) -> Result<Reply> {
    let mut req = http::Request::builder().method("POST").uri(format!("{}://{}{path}", if t.tls { "https" } else { "http" }, t.authority())).header("content-type", "application/grpc").header("te", "trailers").header("user-agent", "oskl-code");
    for (k, v) in metadata {
        let k = k.to_ascii_lowercase();
        // The ones gRPC sets itself (and `:` ones) aren't the user's to change.
        if k.starts_with(':') || matches!(k.as_str(), "content-type" | "te" | "content-length" | "host" | "connection") || k.ends_with("-bin") {
            continue;
        }
        req = req.header(k, v);
    }
    let req = req.body(()).map_err(|e| anyhow!("The metadata isn't valid: {e}"))?;
    let mut s = send.clone().ready().await.map_err(|e| anyhow!("{e}"))?;
    let (resp, mut stream) = s.send_request(req, false).map_err(|e| anyhow!("{e}"))?;
    for (i, m) in messages.iter().enumerate() {
        stream.send_data(frame(m).into(), i + 1 == messages.len()).map_err(|e| anyhow!("{e}"))?;
    }
    let resp = resp.await.map_err(|e| anyhow!("{e}"))?;
    let (head, body) = resp.into_parts();
    Ok(Reply { head, body, buf: Vec::new() })
}

impl Reply {
    /// The next message; None at the end of the body.
    async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            if self.buf.len() >= 5 {
                let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
                if len > MAX_MESSAGE {
                    bail!("A message of {len} bytes is too big.");
                }
                if self.buf.len() >= 5 + len {
                    if self.buf[0] != 0 {
                        bail!("The server compressed a message; compression isn't supported.");
                    }
                    let m = self.buf[5..5 + len].to_vec();
                    self.buf.drain(..5 + len);
                    return Ok(Some(m));
                }
            }
            match self.body.data().await {
                Some(Ok(chunk)) => {
                    self.body.flow_control().release_capacity(chunk.len()).ok();
                    self.buf.extend_from_slice(&chunk);
                }
                Some(Err(e)) => bail!("{e}"),
                None if self.buf.is_empty() => return Ok(None),
                None => bail!("The reply was cut short."),
            }
        }
    }

    /// gRPC's status: in the trailers, or in the head when there was no body.
    async fn status(&mut self) -> Result<(i32, String)> {
        let trailers = self.body.trailers().await.map_err(|e| anyhow!("{e}"))?;
        let get = |k: &str| trailers.as_ref().and_then(|t| t.get(k)).or_else(|| self.head.headers.get(k)).and_then(|v| v.to_str().ok()).map(str::to_string);
        match get("grpc-status") {
            Some(c) => Ok((c.trim().parse().unwrap_or(2), get("grpc-message").map(|m| decode_message(&m)).unwrap_or_default())),
            None => bail!("The server ended the call without a gRPC status."),
        }
    }

    fn check_head(&self) -> Result<()> {
        let ct = self.head.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
        if self.head.status != 200 || (!ct.starts_with("application/grpc") && !self.head.headers.contains_key("grpc-status")) {
            bail!("The server answered HTTP {} {}, not gRPC. Is this a gRPC server (and TLS the right setting)?", self.head.status.as_u16(), if ct.is_empty() { String::new() } else { format!("({ct})") });
        }
        Ok(())
    }
}

/// `grpc-message` is percent-encoded.
fn decode_message(s: &str) -> String {
    super::send::decode(s)
}

pub fn status_name(code: i32) -> &'static str {
    const NAMES: [&str; 17] = ["OK", "CANCELLED", "UNKNOWN", "INVALID_ARGUMENT", "DEADLINE_EXCEEDED", "NOT_FOUND", "ALREADY_EXISTS", "PERMISSION_DENIED", "RESOURCE_EXHAUSTED", "FAILED_PRECONDITION", "ABORTED", "OUT_OF_RANGE", "UNIMPLEMENTED", "INTERNAL", "UNAVAILABLE", "DATA_LOSS", "UNAUTHENTICATED"];
    NAMES.get(code as usize).copied().unwrap_or("UNKNOWN")
}

// ---------------------------------------------------------------- reflection

/// The services a server tells about: grpc.reflection's messages, only the parts used.
#[derive(Clone, PartialEq, prost::Message)]
struct ReflectionRequest {
    #[prost(string, tag = "1")]
    host: String,
    #[prost(oneof = "question::Kind", tags = "3, 4, 7")]
    kind: Option<question::Kind>,
}

mod question {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(string, tag = "3")]
        FileByFilename(String),
        #[prost(string, tag = "4")]
        FileContainingSymbol(String),
        #[prost(string, tag = "7")]
        ListServices(String),
    }
}

#[derive(Clone, PartialEq, prost::Message)]
struct ReflectionResponse {
    #[prost(oneof = "answer::Kind", tags = "4, 6, 7")]
    kind: Option<answer::Kind>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Files {
    #[prost(bytes = "vec", repeated, tag = "1")]
    file_descriptor_proto: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Services {
    #[prost(message, repeated, tag = "1")]
    service: Vec<ServiceName>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ServiceName {
    #[prost(string, tag = "1")]
    name: String,
}

#[derive(Clone, PartialEq, prost::Message)]
struct ReflectionError {
    #[prost(int32, tag = "1")]
    code: i32,
    #[prost(string, tag = "2")]
    message: String,
}

mod answer {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "4")]
        Files(super::Files),
        #[prost(message, tag = "6")]
        Services(super::Services),
        #[prost(message, tag = "7")]
        Error(super::ReflectionError),
    }
}

/// Sends the questions on one stream and returns the answers, in order.
async fn ask(send: &Sender, t: &Target, service: &str, metadata: &[(String, String)], questions: Vec<question::Kind>) -> Result<Vec<answer::Kind>> {
    let n = questions.len();
    let msgs: Vec<Vec<u8>> = questions.into_iter().map(|k| ReflectionRequest { host: t.host.clone(), kind: Some(k) }.encode_to_vec()).collect();
    let mut reply = open(send, t, &format!("/{service}/ServerReflectionInfo"), metadata, &msgs).await?;
    reply.check_head()?;
    let mut out = Vec::new();
    while out.len() < n {
        let Some(m) = reply.next().await? else { break };
        out.push(ReflectionResponse::decode(m.as_slice())?.kind.ok_or_else(|| anyhow!("The server's answer was empty."))?);
    }
    let (code, message) = reply.status().await.unwrap_or((0, String::new()));
    if code != 0 && out.len() < n {
        bail!("{} ({}){}", status_name(code), code, if message.is_empty() { String::new() } else { format!(": {message}") });
    }
    if out.len() < n {
        bail!("The server answered {} of {n} questions.", out.len());
    }
    out.into_iter().map(|k| if let answer::Kind::Error(e) = k { Err(anyhow!("The server says: {}", e.message)) } else { Ok(k) }).collect()
}

/// The server's services as descriptors, through its reflection service (v1, else v1alpha).
pub async fn reflect(t: &Target, verify_tls: bool, metadata: &[(String, String)]) -> Result<DescriptorPool> {
    let send = connect(t, verify_tls).await?;
    let mut last = anyhow!("The server has no reflection service.");
    for service in ["grpc.reflection.v1.ServerReflection", "grpc.reflection.v1alpha.ServerReflection"] {
        match reflect_with(&send, t, service, metadata).await {
            Ok(p) => return Ok(p),
            Err(e) => last = e,
        }
    }
    Err(anyhow!("{last}. Pick a .proto file instead, or turn reflection on in the server."))
}

async fn reflect_with(send: &Sender, t: &Target, service: &str, metadata: &[(String, String)]) -> Result<DescriptorPool> {
    let answer::Kind::Services(list) = ask(send, t, service, metadata, vec![question::Kind::ListServices(String::new())]).await?.remove(0) else { bail!("The server didn't list its services.") };
    let names: Vec<String> = list.service.into_iter().map(|s| s.name).filter(|n| !n.starts_with("grpc.reflection.")).collect();
    let mut files: HashMap<String, FileDescriptorProto> = HashMap::new();
    let mut questions: Vec<question::Kind> = names.iter().map(|n| question::Kind::FileContainingSymbol(n.clone())).collect();
    // What the files import and wasn't sent along is asked for, a few rounds at most.
    for _ in 0..6 {
        if questions.is_empty() {
            break;
        }
        for a in ask(send, t, service, metadata, std::mem::take(&mut questions)).await? {
            if let answer::Kind::Files(f) = a {
                for bytes in f.file_descriptor_proto {
                    let fd = FileDescriptorProto::decode(bytes.as_slice())?;
                    files.entry(fd.name().to_string()).or_insert(fd);
                }
            }
        }
        let missing: HashSet<String> = files.values().flat_map(|f| f.dependency.iter().cloned()).filter(|d| !files.contains_key(d)).collect();
        questions = missing.into_iter().map(question::Kind::FileByFilename).collect();
    }
    let mut pool = DescriptorPool::new();
    pool.add_file_descriptor_protos(dependency_order(files)).map_err(|e| anyhow!("The server's descriptors don't fit together: {e}"))?;
    Ok(pool)
}

/// Files with what they import first (the pool needs it so).
fn dependency_order(mut files: HashMap<String, FileDescriptorProto>) -> Vec<FileDescriptorProto> {
    fn visit(name: &str, files: &mut HashMap<String, FileDescriptorProto>, out: &mut Vec<FileDescriptorProto>) {
        let Some(f) = files.remove(name) else { return };
        for d in f.dependency.clone() {
            visit(&d, files, out);
        }
        out.push(f);
    }
    let mut names: Vec<String> = files.keys().cloned().collect();
    names.sort();
    let mut out = Vec::new();
    for n in names {
        visit(&n, &mut files, &mut out);
    }
    out
}

// ---------------------------------------------------------------- a call

/// Where the schema comes from for a call or a load.
pub fn pool_from_file(g: &Grpc, base: Option<&Path>) -> Result<DescriptorPool> {
    let resolve = |p: &str| {
        let p = PathBuf::from(p);
        match base {
            Some(b) if p.is_relative() => b.join(p),
            _ => p,
        }
    };
    load_proto(&resolve(&g.proto), &g.imports.iter().map(|i| resolve(i)).collect::<Vec<_>>())
}

/// What the request's own metadata and auth add up to.
pub fn metadata(ready: &Ready) -> Vec<(String, String)> {
    let mut md = ready.headers.clone();
    let mut set = |k: &str, v: String| {
        md.retain(|(h, _)| !h.eq_ignore_ascii_case(k));
        md.push((k.to_string(), v));
    };
    match &ready.auth {
        Auth::Bearer { token, prefix } => set("authorization", format!("{} {token}", if prefix.is_empty() { "Bearer" } else { prefix })),
        Auth::Basic { user, pass } => set("authorization", format!("Basic {}", super::send::base64(format!("{user}:{pass}").as_bytes()))),
        Auth::Apikey { key, value, query: false } => set(key, value.clone()),
        _ => {}
    }
    md
}

/// Loads the services for the method picker: from the file, or by asking the server.
pub fn load(ready: Ready, g: Grpc, base: Option<PathBuf>) -> impl std::future::Future<Output = Result<DescriptorPool>> + Send + 'static {
    async move {
        if !g.proto.trim().is_empty() {
            return pool_from_file(&g, base.as_deref());
        }
        let t = Target::parse(&ready.url)?;
        reflect(&t, ready.settings.verify_tls, &metadata(&ready)).await
    }
}

/// Makes the call (on the database thread's runtime): events come out of the returned `Live`,
/// and `Close` (or dropping it) cancels the call.
pub fn call(ready: Ready, g: Grpc, base: Option<PathBuf>) -> Live {
    let (ctx, mut crx) = tokio::sync::mpsc::unbounded_channel::<super::ws::Command>();
    let (etx, erx) = mpsc::unbounded();
    crate::db::engine::runtime().spawn(async move {
        let started = Instant::now();
        let result = tokio::select! {
            r = run(ready, g, None, base, etx.clone(), started) => r,
            // Close, or the tab letting go of it.
            _ = async { while let Some(c) = crx.recv().await { if matches!(c, super::ws::Command::Close) { break } } } => Ok(Some("Cancelled".to_string())),
        };
        match result {
            Ok(Some(reason)) => etx.unbounded_send(Event::Closed { reason }).ok(),
            Ok(None) => None,
            Err(e) => etx.unbounded_send(Event::Error(format!("{e}"))).ok(),
        };
    });
    Live { commands: ctx, events: erx }
}

/// Ok(Some(why)): the call ended, and why; Ok(None): it ended with an error already reported.
async fn run(ready: Ready, g: Grpc, pool: Option<DescriptorPool>, base: Option<PathBuf>, events: mpsc::UnboundedSender<Event>, started: Instant) -> Result<Option<String>> {
    let t = Target::parse(&ready.url)?;
    let md = metadata(&ready);
    let pool = match pool {
        Some(p) => p,
        None if !g.proto.trim().is_empty() => pool_from_file(&g, base.as_deref())?,
        None => reflect(&t, ready.settings.verify_tls, &md).await?,
    };
    let method = find_method(&pool, &g.method)?;
    if method.is_client_streaming() {
        bail!("{} streams from the client, which isn't supported yet (unary and server streaming calls are).", method.name());
    }
    let text = match &ready.body {
        Body::Json { text } | Body::Text { text } => text.clone(),
        _ => String::new(),
    };
    let message = to_message(method.input(), &text)?;
    let send = connect(&t, ready.settings.verify_tls).await?;
    let ms = || started.elapsed().as_millis() as u64;
    events.unbounded_send(Event::Sent { text: to_json(&message), ms: ms() }).ok();
    let wait = Duration::from_millis(ready.settings.timeout_ms.max(1));
    let mut reply = tokio::time::timeout(wait, open(&send, &t, &g.method, &md, &[message.encode_to_vec()])).await.map_err(|_| anyhow!("No answer in {} s.", wait.as_secs()))??;
    reply.check_head()?;
    events.unbounded_send(Event::Open { status: reply.head.status.as_u16(), headers: reply.head.headers.iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect() }).ok();
    // A unary call has a time limit; a stream goes on until it ends or is cancelled.
    let streaming = method.is_server_streaming();
    loop {
        let next = if streaming { reply.next().await } else { tokio::time::timeout(wait, reply.next()).await.map_err(|_| anyhow!("The answer didn't come in {} s.", wait.as_secs()))? };
        let Some(m) = next? else { break };
        let msg = DynamicMessage::decode(method.output(), m.as_slice()).map_err(|e| anyhow!("The reply isn't a {}: {e}", method.output().name()))?;
        events.unbounded_send(Event::Message { text: to_json(&msg), binary: false, event: String::new(), id: String::new(), ms: ms() }).ok();
    }
    let (code, message) = reply.status().await?;
    if code == 0 {
        Ok(Some("OK".into()))
    } else {
        events.unbounded_send(Event::Error(format!("{} ({code}){}", status_name(code), if message.is_empty() { String::new() } else { format!(": {message}") }))).ok();
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::send::Ready;

    const PROTO: &str = r#"syntax = "proto3";
package demo;
import "google/protobuf/timestamp.proto";
service Greeter {
  rpc Hello (HelloRequest) returns (HelloReply);
  rpc Watch (HelloRequest) returns (stream HelloReply);
  rpc Upload (stream HelloRequest) returns (HelloReply);
}
message HelloRequest { string name = 1; int64 count = 2; repeated string tags = 3; Mood mood = 4; oneof who { string a = 5; string b = 6; } google.protobuf.Timestamp at = 7; }
message HelloReply { string text = 1; }
enum Mood { CALM = 0; LOUD = 1; }
"#;

    fn pool() -> DescriptorPool {
        let dir = std::env::temp_dir().join(format!("oskl-grpc-{}", super::super::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("demo.proto"), PROTO).unwrap();
        load_proto(&dir.join("demo.proto"), &[]).unwrap()
    }

    #[test]
    fn a_proto_file_gives_methods_a_template_and_json_messages() {
        let pool = pool();
        let m = methods(&pool);
        assert_eq!(m.iter().map(|m| (m.path.as_str(), m.kind())).collect::<Vec<_>>(), [("/demo.Greeter/Hello", "unary"), ("/demo.Greeter/Watch", "server-streaming"), ("/demo.Greeter/Upload", "client-streaming")]);
        let input = find_method(&pool, "/demo.Greeter/Hello").unwrap().input();
        let t: serde_json::Value = serde_json::from_str(&template(&input)).unwrap();
        assert_eq!(t["name"], "");
        assert_eq!(t["count"], "0");
        assert_eq!(t["tags"], serde_json::json!([""]));
        assert_eq!(t["mood"], "CALM");
        // Only the first member of a oneof, or the message wouldn't be valid.
        assert!(t.get("a").is_some() && t.get("b").is_none());
        // The template is a valid message, and it survives the wire.
        let msg = to_message(input.clone(), &template(&input)).unwrap();
        let back = DynamicMessage::decode(input, msg.encode_to_vec().as_slice()).unwrap();
        assert_eq!(to_json(&back), to_json(&msg));
        assert!(to_message(find_method(&pool, "/demo.Greeter/Hello").unwrap().input(), r#"{"nope": 1}"#).is_err());
        assert!(find_method(&pool, "/demo.Greeter/Nope").is_err());
    }

    #[test]
    fn addresses_say_where_and_whether_tls() {
        let t = |u: &str| Target::parse(u).unwrap();
        assert_eq!(t("localhost:50051"), Target { host: "localhost".into(), port: 50051, tls: false });
        assert_eq!(t("grpcs://api.example.com"), Target { host: "api.example.com".into(), port: 443, tls: true });
        assert_eq!(t("http://[::1]:9000/x"), Target { host: "::1".into(), port: 9000, tls: false });
        assert!(Target::parse("grpc://").is_err());
        assert_eq!(frame(b"ab"), [0, 0, 0, 0, 2, b'a', b'b']);
        assert_eq!(set_tls("localhost:50051", true), "grpcs://localhost:50051");
        assert_eq!(set_tls("grpcs://h:1", false), "h:1");
        assert_eq!(set_tls("{{host}}:1", true), "grpcs://{{host}}:1");
        assert!(url_tls("https://x") && url_tls("grpcs://x") && !url_tls("grpc://x") && !url_tls("x:1"));
    }

    /// A tiny gRPC server (HTTP/2, one reply message per request, then OK in the trailers)
    /// and the client against it: a unary call and a stream of three.
    #[test]
    fn calls_a_server_unary_and_streaming() {
        let pool = pool();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_pool = pool.clone();
            tokio::spawn(async move {
              // Each call connects on its own.
              while let Ok((tcp, _)) = listener.accept().await {
                let server_pool = server_pool.clone();
                tokio::spawn(async move {
                let mut conn = h2::server::handshake(tcp).await.unwrap();
                while let Some(Ok((req, mut respond))) = conn.accept().await {
                    let pool = server_pool.clone();
                    tokio::spawn(async move {
                        let mut body = req.into_body();
                        let mut got = Vec::new();
                        while let Some(Ok(c)) = body.data().await {
                            body.flow_control().release_capacity(c.len()).ok();
                            got.extend_from_slice(&c);
                        }
                        let input = pool.get_message_by_name("demo.HelloRequest").unwrap();
                        let hello = DynamicMessage::decode(input, &got[5..]).unwrap();
                        let name = hello.get_field_by_name("name").unwrap().as_str().unwrap().to_string();
                        let mut out = respond.send_response(http::Response::builder().header("content-type", "application/grpc").body(()).unwrap(), false).unwrap();
                        let n = if name == "stream" { 3 } else { 1 };
                        for i in 0..n {
                            let mut reply = DynamicMessage::new(pool.get_message_by_name("demo.HelloReply").unwrap());
                            reply.set_field_by_name("text", prost_reflect::Value::String(format!("hi {name} {i}")));
                            out.send_data(frame(&reply.encode_to_vec()).into(), false).unwrap();
                        }
                        let mut tr = http::HeaderMap::new();
                        tr.insert("grpc-status", "0".parse().unwrap());
                        out.send_trailers(tr).unwrap();
                    });
                }
                });
              }
            });
            for (method, name, count) in [("/demo.Greeter/Hello", "ann", 1), ("/demo.Greeter/Watch", "stream", 3)] {
                let ready = Ready { url: format!("grpc://127.0.0.1:{port}"), body: Body::Json { text: format!(r#"{{"name": "{name}"}}"#) }, ..Default::default() };
                let (etx, mut erx) = mpsc::unbounded();
                let r = run(ready, Grpc { method: method.into(), ..Default::default() }, Some(pool.clone()), None, etx, Instant::now()).await.unwrap();
                assert_eq!(r.as_deref(), Some("OK"));
                let mut texts = Vec::new();
                while let Ok(e) = erx.try_recv() {
                    if let Event::Message { text, .. } = e {
                        texts.push(text);
                    }
                }
                assert_eq!(texts.len(), count, "{texts:?}");
                assert!(texts[0].contains(&format!("hi {name} 0")), "{texts:?}");
            }
        });
    }

    /// A server with a reflection service (it answers every question in order, files with
    /// everything they import) and the client reading the services from it.
    #[test]
    fn services_are_read_from_a_servers_reflection() {
        let pool = pool();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let files: Vec<Vec<u8>> = pool.file_descriptor_protos().map(|f| f.encode_to_vec()).collect();
            tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut conn = h2::server::handshake(tcp).await.unwrap();
                while let Some(Ok((req, mut respond))) = conn.accept().await {
                    assert!(req.uri().path().ends_with("/ServerReflectionInfo"));
                    let mut body = req.into_body();
                    let mut got = Vec::new();
                    while let Some(Ok(c)) = body.data().await {
                        body.flow_control().release_capacity(c.len()).ok();
                        got.extend_from_slice(&c);
                    }
                    let mut out = respond.send_response(http::Response::builder().header("content-type", "application/grpc").body(()).unwrap(), false).unwrap();
                    while got.len() >= 5 {
                        let len = u32::from_be_bytes([got[1], got[2], got[3], got[4]]) as usize;
                        let ask = ReflectionRequest::decode(&got[5..5 + len]).unwrap();
                        got.drain(..5 + len);
                        let kind = match ask.kind.unwrap() {
                            question::Kind::ListServices(_) => answer::Kind::Services(Services { service: vec![ServiceName { name: "demo.Greeter".into() }, ServiceName { name: "grpc.reflection.v1.ServerReflection".into() }] }),
                            _ => answer::Kind::Files(Files { file_descriptor_proto: files.clone() }),
                        };
                        out.send_data(frame(&ReflectionResponse { kind: Some(kind) }.encode_to_vec()).into(), false).unwrap();
                    }
                    let mut tr = http::HeaderMap::new();
                    tr.insert("grpc-status", "0".parse().unwrap());
                    out.send_trailers(tr).unwrap();
                }
            });
            let found = reflect(&Target { host: "127.0.0.1".into(), port, tls: false }, true, &[]).await.unwrap();
            assert_eq!(methods(&found).len(), 3);
            assert!(find_method(&found, "/demo.Greeter/Hello").is_ok());
        });
    }

    #[test]
    fn dependencies_come_first() {
        let f = |n: &str, deps: &[&str]| FileDescriptorProto { name: Some(n.into()), dependency: deps.iter().map(|d| d.to_string()).collect(), ..Default::default() };
        let files: HashMap<String, FileDescriptorProto> = [f("a", &["b", "c"]), f("b", &["c"]), f("c", &[])].into_iter().map(|f| (f.name().to_string(), f)).collect();
        assert_eq!(dependency_order(files).iter().map(|f| f.name()).collect::<Vec<_>>(), ["c", "b", "a"]);
    }
}
