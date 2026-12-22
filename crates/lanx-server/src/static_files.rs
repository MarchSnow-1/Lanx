//! 内嵌与目录式静态资源服务：路径解析、MIME、缓存与安全响应头
//! 所有静态路径都按不可信输入处理，目录模式只提供规范化根目录内的常规文件
//!
//! Embedded and directory-based static asset serving: path parsing, MIME types, caching and security response headers
//! Every static path is treated as untrusted input, and directory mode only serves regular files inside the canonical root

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rust_embed::RustEmbed;

use crate::budget::{ResponseBudget, ResponseGuard};

/// 未配置 `web_csp` 时使用的默认 CSP 响应头值
/// Default CSP response header value used when `web_csp` is not configured
pub const DEFAULT_WEB_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

/// 单个静态文件允许读取的最大字节数（16 MiB）
/// Maximum bytes read from one static file (16 MiB)
pub const MAX_STATIC_FILE_BYTES: usize = 16 * 1024 * 1024;

/// 单个路径段解码后的最大字节数
/// Maximum decoded bytes of one path segment
const MAX_SEGMENT_BYTES: usize = 1024;

/// 整条静态路径解码后的最大字节数
/// Maximum decoded bytes of a whole static path
const MAX_PATH_BYTES: usize = 1024;

/// 编译时从 `web/dist` 内嵌的默认前端资源
/// Default frontend assets embedded from `web/dist` at compile time
#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../web/dist/"]
struct WebAssets;

/// 静态资源响应的中间形态，由 Web 层转换为连接层响应类型
/// Intermediate static asset response converted into the connection layer response type by the web layer
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticResponse {
    /// HTTP 状态码
    /// HTTP status code
    pub status: u16,
    /// Content-Type 头值
    /// Content-Type header value
    pub content_type: String,
    /// 除 Content-Type 外的响应头
    /// Response headers other than Content-Type
    pub headers: Vec<(String, String)>,
    /// 响应正文
    /// Response body
    pub body: Vec<u8>,
}

/// 带响应预算凭证的静态结果，凭证需由调用方挂到连接层响应上并在写出后释放
/// Static result carrying a response budget voucher; the caller attaches the voucher to the connection layer response and releases it after writing
#[derive(Debug)]
pub struct ServedResponse {
    /// 状态码、响应头与正文
    /// Status code, response headers and body
    pub response: StaticResponse,
    /// 成功读取文件时的预算凭证
    /// Budget voucher when a file was read successfully
    pub guard: Option<ResponseGuard>,
}

/// 配置的 `web_dir` 无法作为静态根目录使用
/// The configured `web_dir` cannot be used as a static root
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidWebDir;

impl fmt::Display for InvalidWebDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "is not an existing directory")
    }
}

impl std::error::Error for InvalidWebDir {}

/// 静态路径解析失败的原因，不携带原始路径
/// Reason static path parsing failed, carrying no raw path
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InvalidPath;

enum AssetSource {
    Embedded,
    Directory { root: PathBuf },
}

enum LoadOutcome {
    Found {
        body: Vec<u8>,
        guard: Option<ResponseGuard>,
    },
    Missing,
    Rejected,
    BudgetExceeded,
}

/// 静态资源服务：内嵌默认前端或规范化后的自定义目录
/// Static asset server: the embedded default frontend or a canonicalized custom directory
pub struct StaticServer {
    source: AssetSource,
    csp: String,
}

impl fmt::Debug for StaticServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = match &self.source {
            AssetSource::Embedded => "embedded",
            AssetSource::Directory { .. } => "directory",
        };
        f.debug_struct("StaticServer")
            .field("source", &source)
            .finish()
    }
}

impl StaticServer {
    /// 使用内嵌默认前端创建静态服务
    /// Create a static server backed by the embedded default frontend
    pub fn embedded(csp: Option<&str>) -> Self {
        Self {
            source: AssetSource::Embedded,
            csp: csp.unwrap_or(DEFAULT_WEB_CSP).to_owned(),
        }
    }

    /// 使用自定义目录创建静态服务，根目录必须能规范化、是已存在的目录，Unix 下还要求组与其他用户不可写
    /// Create a static server backed by a custom directory; the root must canonicalize, be an existing directory and, on Unix, not be group- or world-writable
    pub fn from_directory(directory: &Path, csp: Option<&str>) -> Result<Self, InvalidWebDir> {
        let root = directory.canonicalize().map_err(|_| InvalidWebDir)?;
        let metadata = std::fs::metadata(&root).map_err(|_| InvalidWebDir)?;
        if !metadata.is_dir() || !permissions_are_restricted(&metadata) {
            return Err(InvalidWebDir);
        }
        Ok(Self {
            source: AssetSource::Directory { root },
            csp: csp.unwrap_or(DEFAULT_WEB_CSP).to_owned(),
        })
    }

    /// 处理一个非 API 静态请求，只允许 GET，其他方法返回 405
    /// Handle one non-API static request; only GET is allowed and other methods return 405
    pub fn handle(&self, method: &str, raw_path: &str) -> StaticResponse {
        self.serve(method, raw_path, None).response
    }

    /// 在全局响应预算下处理一个非 API 静态请求，成功读取的文件会预留预算并返回凭证
    /// Handle one non-API static request under the global response budget; a successfully read file reserves budget and returns a voucher
    pub fn handle_with_budget(
        &self,
        method: &str,
        raw_path: &str,
        budget: &Arc<ResponseBudget>,
    ) -> ServedResponse {
        self.serve(method, raw_path, Some(budget))
    }

    fn serve(
        &self,
        method: &str,
        raw_path: &str,
        budget: Option<&Arc<ResponseBudget>>,
    ) -> ServedResponse {
        if method != "GET" {
            return plain(self.error_response(405, "method_not_allowed"));
        }
        let Ok(segments) = decode_path(raw_path) else {
            return plain(self.error_response(400, "bad_request"));
        };
        let relative = if segments.is_empty() {
            "index.html".to_owned()
        } else {
            segments.join("/")
        };
        match self.load(&segments, &relative, budget) {
            LoadOutcome::Found { body, guard } => {
                return ServedResponse {
                    response: self.file_response(&relative, body),
                    guard,
                };
            }
            LoadOutcome::BudgetExceeded => {
                return plain(self.error_response(503, "internal_error"));
            }
            LoadOutcome::Rejected => {
                return plain(self.error_response(404, "not_found"));
            }
            LoadOutcome::Missing => {}
        }
        let fallback_allowed = segments
            .last()
            .map(|segment| Path::new(segment).extension().is_none())
            .unwrap_or(true);
        if fallback_allowed {
            match self.load(&["index.html".to_owned()], "index.html", budget) {
                LoadOutcome::Found { body, guard } => {
                    return ServedResponse {
                        response: self.file_response("index.html", body),
                        guard,
                    };
                }
                LoadOutcome::BudgetExceeded => {
                    return plain(self.error_response(503, "internal_error"));
                }
                LoadOutcome::Missing | LoadOutcome::Rejected => {}
            }
        }
        plain(self.error_response(404, "not_found"))
    }

    fn load(
        &self,
        segments: &[String],
        relative: &str,
        budget: Option<&Arc<ResponseBudget>>,
    ) -> LoadOutcome {
        match &self.source {
            AssetSource::Embedded => {
                let Some(file) = WebAssets::get(relative) else {
                    return LoadOutcome::Missing;
                };
                let len = file.data.len();
                if len > MAX_STATIC_FILE_BYTES {
                    return LoadOutcome::Rejected;
                }
                let guard = match budget {
                    Some(budget) => match budget.try_reserve(len) {
                        Some(guard) => Some(guard),
                        None => return LoadOutcome::BudgetExceeded,
                    },
                    None => None,
                };
                LoadOutcome::Found {
                    body: file.data.into_owned(),
                    guard,
                }
            }
            AssetSource::Directory { root } => load_directory_file(root, segments, budget),
        }
    }

    fn file_response(&self, relative: &str, body: Vec<u8>) -> StaticResponse {
        let mut headers = self.security_headers();
        headers.push((
            "Cache-Control".to_owned(),
            cache_control(relative).to_owned(),
        ));
        StaticResponse {
            status: 200,
            content_type: mime_type(relative).to_owned(),
            headers,
            body,
        }
    }

    fn error_response(&self, status: u16, code: &str) -> StaticResponse {
        let mut headers = self.security_headers();
        headers.push(("Cache-Control".to_owned(), "no-store".to_owned()));
        if status == 405 {
            headers.push(("Allow".to_owned(), "GET".to_owned()));
        }
        StaticResponse {
            status,
            content_type: "application/json".to_owned(),
            headers,
            body: format!("{{\"ok\":false,\"error\":\"{code}\"}}").into_bytes(),
        }
    }

    fn security_headers(&self) -> Vec<(String, String)> {
        let mut headers = Vec::with_capacity(7);
        headers.push(("X-Content-Type-Options".to_owned(), "nosniff".to_owned()));
        headers.push(("Referrer-Policy".to_owned(), "no-referrer".to_owned()));
        headers.push(("X-Frame-Options".to_owned(), "DENY".to_owned()));
        headers.push((
            "Permissions-Policy".to_owned(),
            "camera=(), microphone=(), geolocation=()".to_owned(),
        ));
        headers.push(("Content-Security-Policy".to_owned(), self.csp.clone()));
        headers
    }
}

fn plain(response: StaticResponse) -> ServedResponse {
    ServedResponse {
        response,
        guard: None,
    }
}

/// 读取规范化根目录内的常规文件，先按 metadata 大小预留预算再读入正文
/// Read a regular file inside the canonical root, reserving budget from its metadata size before reading the body
fn load_directory_file(
    root: &Path,
    segments: &[String],
    budget: Option<&Arc<ResponseBudget>>,
) -> LoadOutcome {
    let mut candidate = root.to_path_buf();
    for segment in segments {
        candidate.push(segment);
    }
    let Ok(canonical) = candidate.canonicalize() else {
        return LoadOutcome::Missing;
    };
    if !canonical.starts_with(root) {
        return LoadOutcome::Rejected;
    }
    let Ok(metadata) = std::fs::metadata(&canonical) else {
        return LoadOutcome::Missing;
    };
    if !metadata.is_file() {
        return LoadOutcome::Missing;
    }
    let max_bytes = u64::try_from(MAX_STATIC_FILE_BYTES).unwrap_or(u64::MAX);
    if metadata.len() > max_bytes || !permissions_are_restricted(&metadata) {
        return LoadOutcome::Rejected;
    }
    let Ok(len) = usize::try_from(metadata.len()) else {
        return LoadOutcome::Rejected;
    };
    let guard = match budget {
        Some(budget) => match budget.try_reserve(len) {
            Some(guard) => Some(guard),
            None => return LoadOutcome::BudgetExceeded,
        },
        None => None,
    };
    let Ok(mut file) = File::open(&canonical) else {
        return LoadOutcome::Missing;
    };
    let Ok(opened) = file.metadata() else {
        return LoadOutcome::Missing;
    };
    if !opened.is_file() || opened.len() > max_bytes || !permissions_are_restricted(&opened) {
        return LoadOutcome::Rejected;
    }

    // 先按 metadata 大小分配正文缓冲，读取循环以预留字节数为上限
    // Allocate the body buffer from the metadata size first so the read loop is bounded by the reserved bytes
    let mut body = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        match file.read(&mut body[filled..]) {
            Ok(0) => {
                body.truncate(filled);
                break;
            }
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return LoadOutcome::Missing,
        }
    }
    if filled == len {
        // 文件在 metadata 之后变长时拒绝，避免读出超过预留大小的内容
        // Reject a file that grew after the metadata check so reading cannot exceed the reserved size
        let mut extra = [0u8; 1];
        loop {
            match file.read(&mut extra) {
                Ok(0) => break,
                Ok(_) => return LoadOutcome::Rejected,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return LoadOutcome::Missing,
            }
        }
    }
    LoadOutcome::Found { body, guard }
}

/// Unix 下要求文件或目录的权限位不含组与其他用户的写权限；非 Unix 平台直接通过
/// On Unix require file or directory permission bits without group or other write access; non-Unix platforms have no matching bits and return true
#[cfg(unix)]
fn permissions_are_restricted(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o022 == 0
}

/// 非 Unix 平台没有对应的权限位检查，因此直接通过
/// Non-Unix platforms have no matching permission bits to inspect, so the check passes
#[cfg(not(unix))]
fn permissions_are_restricted(_metadata: &std::fs::Metadata) -> bool {
    true
}

/// 把原始路径按 `/` 分段并做一次百分号解码，拒绝空段、点段、斜杠、反斜杠、冒号、控制字符与超长路径
/// Split the raw path on `/` and percent-decode once, rejecting empty segments, dot segments, slashes, backslashes, colons, control characters and oversized paths
fn decode_path(raw_path: &str) -> Result<Vec<String>, InvalidPath> {
    let Some(rest) = raw_path.strip_prefix('/') else {
        return Err(InvalidPath);
    };
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let mut segments = Vec::new();
    let mut total = 0usize;
    for raw_segment in rest.split('/') {
        if raw_segment.is_empty() {
            return Err(InvalidPath);
        }
        let decoded = percent_decode(raw_segment)?;
        if decoded.is_empty() || decoded.len() > MAX_SEGMENT_BYTES {
            return Err(InvalidPath);
        }
        let text = String::from_utf8(decoded).map_err(|_| InvalidPath)?;
        if text == "." || text == ".." {
            return Err(InvalidPath);
        }
        if text.chars().any(|character| {
            character.is_control() || matches!(character, '\\' | '/' | ':' | '?' | '#')
        }) {
            return Err(InvalidPath);
        }
        total = total.saturating_add(text.len());
        if total > MAX_PATH_BYTES {
            return Err(InvalidPath);
        }
        segments.push(text);
    }
    Ok(segments)
}

/// 对单个路径段做一次百分号解码，非法转义序列返回错误
/// Percent-decode one path segment once, returning an error for a malformed escape sequence
fn percent_decode(input: &str) -> Result<Vec<u8>, InvalidPath> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex_value);
            let low = bytes.get(index + 2).copied().and_then(hex_value);
            let (Some(high), Some(low)) = (high, low) else {
                return Err(InvalidPath);
            };
            output.push((high << 4) | low);
            index += 3;
        } else {
            output.push(byte);
            index += 1;
        }
    }
    Ok(output)
}

/// 对单个 URL 路径段或查询参数值做一次百分号解码，要求结果是 UTF-8 且不含控制字符
/// Percent-decode one URL path segment or query parameter value once, requiring valid UTF-8 without control characters
pub fn decode_component(input: &str) -> Option<String> {
    let decoded = percent_decode(input).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 根据扩展名返回静态文件的 MIME 类型，未知扩展名回退为二进制流
/// Return the static file MIME type from its extension, falling back to a binary stream for unknown extensions
fn mime_type(relative: &str) -> &'static str {
    let extension = Path::new(relative)
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("avif") => "image/avif",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("wasm") => "application/wasm",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

/// 根据资源路径返回缓存策略：入口文件不缓存，`assets/` 下长期不可变缓存，其余缓存一小时
/// Return the caching policy from the asset path: no-cache for the entry file, long immutable caching under `assets/` and one-hour caching otherwise
fn cache_control(relative: &str) -> &'static str {
    if relative == "index.html" {
        "no-cache"
    } else if relative.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600"
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::{
        DEFAULT_WEB_CSP, InvalidWebDir, MAX_STATIC_FILE_BYTES, StaticServer, decode_path, mime_type,
    };
    use crate::budget::{MAX_WEB_RESPONSE_BYTES, ResponseBudget};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!("lanx-server-static-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary directory");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("restrict the temporary directory");
            }
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(root: &Path, relative: &str, contents: &[u8]) {
        let target = root.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("create the parent directory");
        }
        std::fs::write(&target, contents).expect("write the example file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644))
                .expect("restrict the example file");
        }
    }

    fn header<'a>(response: &'a super::StaticResponse, name: &str) -> Option<&'a str> {
        response
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn directory_server(name: &str, csp: Option<&str>) -> (TempDir, StaticServer) {
        let directory = TempDir::new(name);
        write(
            directory.path(),
            "index.html",
            b"<!doctype html><title>example</title>",
        );
        write(
            directory.path(),
            "assets/example.js",
            b"console.log('example');",
        );
        write(
            directory.path(),
            "assets/example.css",
            b"body { color: black; }",
        );
        write(directory.path(), "assets/example.woff2", b"example-font");
        write(directory.path(), "example.txt", b"example text");
        write(directory.path(), "example.unknown", b"example bytes");
        let server =
            StaticServer::from_directory(directory.path(), csp).expect("valid static directory");
        (directory, server)
    }

    #[test]
    fn serves_the_embedded_default_assets_and_spa_fallback() {
        let server = StaticServer::embedded(None);
        let root = server.handle("GET", "/");
        assert_eq!(root.status, 200);
        assert_eq!(root.content_type, "text/html; charset=utf-8");
        assert_eq!(header(&root, "Cache-Control"), Some("no-cache"));
        assert_eq!(
            header(&root, "Content-Security-Policy"),
            Some(DEFAULT_WEB_CSP)
        );
        assert_eq!(header(&root, "X-Content-Type-Options"), Some("nosniff"));
        assert_eq!(header(&root, "Referrer-Policy"), Some("no-referrer"));
        assert_eq!(header(&root, "X-Frame-Options"), Some("DENY"));
        assert_eq!(
            header(&root, "Permissions-Policy"),
            Some("camera=(), microphone=(), geolocation=()")
        );

        let fallback = server.handle("GET", "/server/example-agent-01");
        assert_eq!(fallback.status, 200);
        assert_eq!(fallback.body, root.body);
        assert_eq!(header(&fallback, "Cache-Control"), Some("no-cache"));

        let missing_asset = server.handle("GET", "/assets/example-missing.js");
        assert_eq!(missing_asset.status, 404);
        assert_eq!(header(&missing_asset, "Cache-Control"), Some("no-store"));

        let missing_page = server.handle("GET", "/example/missing");
        assert_eq!(missing_page.status, 200);
        assert_eq!(missing_page.body, root.body);

        let post = server.handle("POST", "/");
        assert_eq!(post.status, 405);
        assert_eq!(header(&post, "Allow"), Some("GET"));
        assert!(String::from_utf8_lossy(&post.body).contains("method_not_allowed"));
    }

    #[test]
    fn applies_a_custom_csp_when_configured() {
        let server = StaticServer::embedded(Some("default-src 'none'"));
        let response = server.handle("GET", "/");
        assert_eq!(
            header(&response, "Content-Security-Policy"),
            Some("default-src 'none'")
        );

        let error = server.handle("GET", "/assets/example-missing.js");
        assert_eq!(
            header(&error, "Content-Security-Policy"),
            Some("default-src 'none'")
        );
    }

    #[test]
    fn serves_directory_files_with_mime_and_cache_headers() {
        let (_directory, server) = directory_server("files", None);

        let index = server.handle("GET", "/");
        assert_eq!(index.status, 200);
        assert_eq!(index.content_type, "text/html; charset=utf-8");
        assert_eq!(header(&index, "Cache-Control"), Some("no-cache"));
        assert_eq!(header(&index, "X-Frame-Options"), Some("DENY"));
        assert!(String::from_utf8_lossy(&index.body).contains("example"));

        let script = server.handle("GET", "/assets/example.js");
        assert_eq!(script.status, 200);
        assert_eq!(script.content_type, "text/javascript; charset=utf-8");
        assert_eq!(
            header(&script, "Cache-Control"),
            Some("public, max-age=31536000, immutable")
        );

        let style = server.handle("GET", "/assets/example.css");
        assert_eq!(style.content_type, "text/css; charset=utf-8");

        let font = server.handle("GET", "/assets/example.woff2");
        assert_eq!(font.content_type, "font/woff2");

        let text = server.handle("GET", "/example.txt");
        assert_eq!(text.status, 200);
        assert_eq!(text.content_type, "text/plain; charset=utf-8");
        assert_eq!(header(&text, "Cache-Control"), Some("public, max-age=3600"));

        let unknown = server.handle("GET", "/example.unknown");
        assert_eq!(unknown.status, 200);
        assert_eq!(unknown.content_type, "application/octet-stream");

        let spa = server.handle("GET", "/server/example-agent-01");
        assert_eq!(spa.status, 200);
        assert_eq!(spa.body, index.body);
        assert_eq!(header(&spa, "Cache-Control"), Some("no-cache"));

        let missing = server.handle("GET", "/assets/example-missing.js");
        assert_eq!(missing.status, 404);
        assert_eq!(missing.content_type, "application/json");
        assert_eq!(header(&missing, "Cache-Control"), Some("no-store"));
    }

    #[test]
    fn maps_known_and_unknown_extensions() {
        assert_eq!(mime_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(
            mime_type("assets/example.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            mime_type("assets/example.mjs"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(mime_type("assets/example.css"), "text/css; charset=utf-8");
        assert_eq!(mime_type("example.json"), "application/json");
        assert_eq!(mime_type("example.map"), "application/json");
        assert_eq!(mime_type("example.svg"), "image/svg+xml");
        assert_eq!(mime_type("example.png"), "image/png");
        assert_eq!(mime_type("example.jpg"), "image/jpeg");
        assert_eq!(mime_type("example.jpeg"), "image/jpeg");
        assert_eq!(mime_type("example.webp"), "image/webp");
        assert_eq!(mime_type("example.gif"), "image/gif");
        assert_eq!(mime_type("example.ico"), "image/x-icon");
        assert_eq!(mime_type("example.woff"), "font/woff");
        assert_eq!(mime_type("example.woff2"), "font/woff2");
        assert_eq!(mime_type("example.ttf"), "font/ttf");
        assert_eq!(mime_type("example.txt"), "text/plain; charset=utf-8");
        assert_eq!(mime_type("example.wasm"), "application/wasm");
        assert_eq!(mime_type("example.unknown"), "application/octet-stream");
        assert_eq!(mime_type("example"), "application/octet-stream");
        assert_eq!(
            mime_type("ASSETS/EXAMPLE.JS"),
            "text/javascript; charset=utf-8"
        );
    }

    #[test]
    fn rejects_traversal_and_malformed_static_paths() {
        let (_directory, server) = directory_server("traversal", None);
        let long_segment = "a".repeat(1025);
        let cases = [
            "..",
            "/../example.txt",
            "/%2e%2e/example.txt",
            "/%2E%2E/example.txt",
            "/%2e%2e%2fexample.txt",
            "/assets/%2fexample.js",
            "/assets/example%2f..%2fexample.js",
            "/assets\\example.js",
            "/assets%5cexample.js",
            "/assets%5Cexample.js",
            "/assets/example.js%00.txt",
            "/assets/example%01.js",
            "/assets/example%7f.js",
            "/assets/example%zz.js",
            "/assets/example%2.js",
            "/%2e/example.txt",
            "/assets//example.js",
            "/assets/example.js/",
            "//example.txt",
            "/assets/example.js?x=1",
            "/example.txt#fragment",
        ];
        for case in cases {
            let response = server.handle("GET", case);
            assert_eq!(response.status, 400, "{case}");
            assert!(
                String::from_utf8_lossy(&response.body).contains("bad_request"),
                "{case}"
            );
        }
        let root = server.handle("GET", "/");
        assert_eq!(root.status, 200);

        let oversized = format!("/assets/{long_segment}.js");
        assert_eq!(server.handle("GET", &oversized).status, 400);
    }

    #[test]
    fn rejects_encoded_nul_and_control_bytes_in_segments() {
        assert!(decode_path("/assets/example%00.js").is_err());
        assert!(decode_path("/assets/example%0a.js").is_err());
        assert!(decode_path("/assets/example%1b.js").is_err());
        assert!(decode_path("/assets/example%09.js").is_err());
        assert!(decode_path("/assets/example%ff.js").is_err());
        assert_eq!(
            decode_path("/assets/example.js").expect("plain path"),
            vec!["assets".to_owned(), "example.js".to_owned()]
        );
        assert_eq!(
            decode_path("/assets/example%20name.js").expect("decoded space"),
            vec!["assets".to_owned(), "example name.js".to_owned()]
        );
        assert_eq!(decode_path("/").expect("root path"), Vec::<String>::new());
    }

    #[test]
    fn rejects_files_above_the_static_size_limit() {
        let directory = TempDir::new("oversized");
        write(directory.path(), "index.html", b"example");
        let oversized = vec![b'x'; MAX_STATIC_FILE_BYTES + 1];
        write(directory.path(), "assets/example-large.txt", &oversized);
        let server = StaticServer::from_directory(directory.path(), None).expect("valid directory");
        assert_eq!(
            server.handle("GET", "/assets/example-large.txt").status,
            404
        );
        assert_eq!(server.handle("GET", "/").status, 200);
    }

    #[test]
    fn rejects_an_invalid_web_directory() {
        let missing =
            std::env::temp_dir().join(format!("lanx-server-static-{}-missing", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing);
        assert_eq!(
            StaticServer::from_directory(&missing, None).expect_err("missing directory"),
            InvalidWebDir
        );
        let _ = missing;

        let directory = TempDir::new("not-a-directory");
        let file = directory.path().join("example.txt");
        std::fs::write(&file, b"example").expect("write the example file");
        assert_eq!(
            StaticServer::from_directory(&file, None).expect_err("file is not a directory"),
            InvalidWebDir
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escapes_from_the_web_directory() {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new("outside");
        write(outside.path(), "example-secret.txt", b"example secret");
        let inside = TempDir::new("inside-symlink");
        write(inside.path(), "index.html", b"example index");
        std::fs::create_dir_all(inside.path().join("assets")).expect("create assets");
        symlink(
            outside.path().join("example-secret.txt"),
            inside.path().join("assets/example-link.txt"),
        )
        .expect("create the file symlink");
        symlink(outside.path(), inside.path().join("linked"))
            .expect("create the directory symlink");

        let server = StaticServer::from_directory(inside.path(), None).expect("valid directory");
        assert_eq!(server.handle("GET", "/assets/example-link.txt").status, 404);
        assert_eq!(
            server.handle("GET", "/linked/example-secret.txt").status,
            404
        );
        assert_eq!(server.handle("GET", "/").status, 200);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_symlink_escapes_from_the_web_directory() {
        use std::os::windows::fs::symlink_file;

        let outside = TempDir::new("outside");
        write(outside.path(), "example-secret.txt", b"example secret");
        let inside = TempDir::new("inside-symlink");
        write(inside.path(), "index.html", b"example index");
        std::fs::create_dir_all(inside.path().join("assets")).expect("create assets");
        if symlink_file(
            outside.path().join("example-secret.txt"),
            inside.path().join("assets/example-link.txt"),
        )
        .is_err()
        {
            // 没有创建符号链接的权限时跳过逃逸断言，Unix 测试会覆盖同一逻辑
            // Skip the escape assertion when creating a symlink is not permitted; the Unix test covers the same logic
            return;
        }

        let server = StaticServer::from_directory(inside.path(), None).expect("valid directory");
        assert_eq!(server.handle("GET", "/assets/example-link.txt").status, 404);
        assert_eq!(server.handle("GET", "/").status, 200);
    }

    #[test]
    fn rejects_files_when_the_response_budget_is_exhausted() {
        let (_directory, server) = directory_server("budget-exhausted", None);
        let budget = Arc::new(ResponseBudget::new(0));
        let response = server.handle_with_budget("GET", "/", &budget);
        assert_eq!(response.response.status, 503);
        assert_eq!(response.response.content_type, "application/json");
        assert_eq!(
            String::from_utf8_lossy(&response.response.body),
            "{\"ok\":false,\"error\":\"internal_error\"}"
        );
        assert_eq!(
            header(&response.response, "Cache-Control"),
            Some("no-store")
        );
        assert_eq!(
            header(&response.response, "Content-Security-Policy"),
            Some(DEFAULT_WEB_CSP)
        );
        assert_eq!(
            header(&response.response, "X-Content-Type-Options"),
            Some("nosniff")
        );
        assert!(response.guard.is_none());
        assert_eq!(budget.used(), 0);

        let small_budget = Arc::new(ResponseBudget::new(10));
        let rejected = server.handle_with_budget("GET", "/assets/example.js", &small_budget);
        assert_eq!(rejected.response.status, 503);
        assert!(rejected.guard.is_none());
        assert_eq!(small_budget.used(), 0);
    }

    #[test]
    fn releases_budget_after_the_guard_drops_and_bounds_concurrent_requests() {
        let (_directory, server) = directory_server("budget-concurrent", None);
        let server = Arc::new(server);
        let script_len = b"console.log('example');".len();
        let budget = Arc::new(ResponseBudget::new(script_len));
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut workers = Vec::new();
        for _ in 0..8 {
            let server = Arc::clone(&server);
            let budget = Arc::clone(&budget);
            let sender = sender.clone();
            workers.push(std::thread::spawn(move || {
                let served = server.handle_with_budget("GET", "/assets/example.js", &budget);
                sender.send(served).expect("send the served response");
            }));
        }
        drop(sender);
        for worker in workers {
            worker.join().expect("worker thread");
        }
        let served: Vec<_> = receiver.into_iter().collect();
        assert_eq!(served.len(), 8);
        let accepted = served
            .iter()
            .filter(|served| served.response.status == 200)
            .count();
        let rejected = served
            .iter()
            .filter(|served| served.response.status == 503)
            .count();
        assert_eq!(accepted, 1);
        assert_eq!(rejected, 7);
        assert_eq!(budget.used(), script_len);

        drop(served);
        assert_eq!(budget.used(), 0);
        let again = server.handle_with_budget("GET", "/assets/example.js", &budget);
        assert_eq!(again.response.status, 200);
        assert!(again.guard.is_some());
        drop(again);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn serves_embedded_assets_under_the_default_response_budget() {
        let server = StaticServer::embedded(None);
        let budget = Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES));
        let root = server.handle_with_budget("GET", "/", &budget);
        assert_eq!(root.response.status, 200);
        assert!(!root.response.body.is_empty());
        assert!(root.guard.is_some());
        assert_eq!(budget.used(), root.response.body.len());
        drop(root);
        assert_eq!(budget.used(), 0);

        let missing = server.handle_with_budget("GET", "/assets/example-missing.js", &budget);
        assert_eq!(missing.response.status, 404);
        assert!(missing.guard.is_none());
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn serves_embedded_build_assets_when_present() {
        let Some(asset) = super::WebAssets::iter().find(|path| path.starts_with("assets/")) else {
            // 占位构建没有 assets 目录时跳过，真实前端构建会覆盖同一路径
            // Skip when a placeholder build has no assets directory; a real frontend build covers the same path
            return;
        };
        let server = StaticServer::embedded(None);
        let response = server.handle("GET", &format!("/{asset}"));
        assert_eq!(response.status, 200, "{asset}");
        assert_eq!(response.content_type, mime_type(&asset), "{asset}");
        assert!(!response.body.is_empty(), "{asset}");
        assert_eq!(
            header(&response, "Cache-Control"),
            Some("public, max-age=31536000, immutable"),
            "{asset}"
        );
        assert_eq!(header(&response, "X-Frame-Options"), Some("DENY"));
    }

    #[cfg(unix)]
    #[test]
    fn budget_check_precedes_opening_the_file() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new("budget-before-open");
        write(directory.path(), "index.html", b"example index");
        let target = directory.path().join("assets/example-unreadable.js");
        std::fs::create_dir_all(target.parent().expect("parent directory")).expect("create assets");
        std::fs::write(&target, b"console.log('example');").expect("write the example file");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000))
            .expect("remove read permission");

        let server = StaticServer::from_directory(directory.path(), None).expect("valid directory");
        let budget = Arc::new(ResponseBudget::new(0));
        let response = server.handle_with_budget("GET", "/assets/example-unreadable.js", &budget);
        // 预算不足在打开文件之前就返回 503；若先打开则会因权限失败而走 404
        // The exhausted budget returns 503 before the file is opened; opening first would fail with 404
        assert_eq!(response.response.status, 503);
        assert!(response.guard.is_none());

        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644))
            .expect("restore the file permissions");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_group_or_world_writable_web_roots() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new("root-permissions");
        write(directory.path(), "index.html", b"example index");
        for mode in [0o777, 0o775, 0o757] {
            std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(mode))
                .expect("widen the root permissions");
            assert_eq!(
                StaticServer::from_directory(directory.path(), None)
                    .expect_err("writable root must be rejected"),
                InvalidWebDir,
                "{mode:o}"
            );
        }
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755))
            .expect("restore the root permissions");
        assert!(StaticServer::from_directory(directory.path(), None).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_group_or_world_writable_files_in_the_web_directory() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new("file-permissions");
        write(directory.path(), "index.html", b"example index");
        write(
            directory.path(),
            "assets/example.js",
            b"console.log('example');",
        );
        let target = directory.path().join("assets/example.js");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644))
            .expect("restrict the example file");
        let server = StaticServer::from_directory(directory.path(), None).expect("valid directory");
        assert_eq!(server.handle("GET", "/assets/example.js").status, 200);

        for mode in [0o666, 0o664, 0o646] {
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode))
                .expect("widen the example file permissions");
            assert_eq!(
                server.handle("GET", "/assets/example.js").status,
                404,
                "{mode:o}"
            );
        }
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))
            .expect("restrict the example file");
        assert_eq!(server.handle("GET", "/assets/example.js").status, 200);
    }
}
