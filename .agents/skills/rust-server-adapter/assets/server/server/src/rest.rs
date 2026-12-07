//! REST response and list conventions shared by every handler.
//!
//! - Success returns the bare resource (`200`), `201` with an optional `Location`
//!   for creation, and `204` without a body when nothing is returned.
//! - Errors are RFC 9457 `application/problem+json`; the HTTP baseline fills the
//!   localized `detail`, `instance` and `request_id`.
//! - Lists use `page`/`page_size` (page mode) or `page_size`/`page_token`
//!   (cursor mode), AIP-132 `order_by`, and RFC 8288 `Link` headers.

use axum::{
    Json,
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};

/// Media type of RFC 9457 error responses.
pub const PROBLEM_JSON: &str = "application/problem+json";
/// Page size used when the client sends none.
pub const DEFAULT_PAGE_SIZE: u32 = 20;
/// Upper bound for any page size.
pub const MAX_PAGE_SIZE: u32 = 100;
/// Upper bound for page numbers, keeping offsets far from overflow.
pub const MAX_PAGE: u32 = 1_000_000;
const MAX_PAGE_TOKEN_BYTES: usize = 1024;

/// Builds an RFC 9457 problem whose `detail` the HTTP baseline localizes from `code`.
pub fn problem(status: StatusCode, code: &str) -> Response {
    problem_with(status, code, Map::new())
}

/// Builds a problem with extension members, for example `errors` or `retry_after`.
pub fn problem_with(status: StatusCode, code: &str, extensions: Map<String, Value>) -> Response {
    let mut body = extensions;
    body.insert("type".into(), "about:blank".into());
    body.insert(
        "title".into(),
        status.canonical_reason().unwrap_or("Error").into(),
    );
    body.insert("status".into(), status.as_u16().into());
    body.insert("detail".into(), code.into());
    body.insert("code".into(), code.into());
    (
        status,
        [(header::CONTENT_TYPE, PROBLEM_JSON)],
        Value::Object(body).to_string(),
    )
        .into_response()
}

/// `200` with the bare resource.
pub fn ok(resource: Value) -> Response {
    Json(resource).into_response()
}

/// `201` with the new resource and, when it has its own URL, a `Location` header.
pub fn created(location: Option<&str>, resource: Value) -> Response {
    let mut response = (StatusCode::CREATED, Json(resource)).into_response();
    if let Some(value) = location.and_then(|value| HeaderValue::from_str(value).ok()) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
}

/// `204` without a body.
pub fn no_content() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

/// One AIP-132 sort key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub column: String,
    pub desc: bool,
}

/// Page-mode request: `?page=1&page_size=20&order_by=created_at desc`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageQuery {
    pub page: u32,
    pub page_size: u32,
    pub order_by: String,
}

impl PageQuery {
    /// Reads and bounds the page parameters from the request URI.
    pub fn from_uri(uri: &Uri) -> Self {
        let mut query = Self {
            page: 1,
            page_size: DEFAULT_PAGE_SIZE,
            order_by: String::new(),
        };
        for (key, value) in query_pairs(uri) {
            match key.as_str() {
                "page" => query.page = value.parse().unwrap_or(1),
                "page_size" => query.page_size = value.parse().unwrap_or(0),
                "order_by" => query.order_by = value.trim().to_owned(),
                _ => {}
            }
        }
        query.page = query.page.clamp(1, MAX_PAGE);
        query.page_size = bound_page_size(query.page_size);
        query
    }

    /// Row offset of the first item on this page.
    pub fn offset(&self) -> u64 {
        u64::from(self.page.saturating_sub(1)) * u64::from(self.page_size)
    }
}

/// Cursor-mode request: `?page_size=20&page_token=<opaque>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorQuery {
    pub page_size: u32,
    pub page_token: Option<String>,
    pub order_by: String,
}

impl CursorQuery {
    /// Reads and bounds the cursor parameters from the request URI.
    pub fn from_uri(uri: &Uri) -> Self {
        let mut query = Self {
            page_size: DEFAULT_PAGE_SIZE,
            page_token: None,
            order_by: String::new(),
        };
        for (key, value) in query_pairs(uri) {
            match key.as_str() {
                "page_size" => query.page_size = value.parse().unwrap_or(0),
                "page_token" if !value.trim().is_empty() => {
                    query.page_token = Some(value.trim().to_owned());
                }
                "order_by" => query.order_by = value.trim().to_owned(),
                _ => {}
            }
        }
        query.page_size = bound_page_size(query.page_size);
        query
    }
}

fn bound_page_size(size: u32) -> u32 {
    if size == 0 {
        DEFAULT_PAGE_SIZE
    } else {
        size.min(MAX_PAGE_SIZE)
    }
}

/// Parses an AIP-132 `order_by` such as `created_at desc,name`, accepting only listed columns.
pub fn parse_order_by(expression: &str, allowed: &[&str]) -> Result<Vec<Order>, Response> {
    let invalid = || problem(StatusCode::BAD_REQUEST, "bad_request");
    if expression.trim().is_empty() {
        return Ok(Vec::new());
    }
    expression
        .split(',')
        .map(|part| {
            let mut fields = part.split_whitespace();
            let column = fields.next().ok_or_else(invalid)?;
            let desc = match fields.next().map(str::to_ascii_lowercase).as_deref() {
                None | Some("asc") => false,
                Some("desc") => true,
                Some(_) => return Err(invalid()),
            };
            if fields.next().is_some() || !allowed.contains(&column) {
                return Err(invalid());
            }
            Ok(Order {
                column: column.to_owned(),
                desc,
            })
        })
        .collect()
}

/// Encodes a cursor position as an opaque URL-safe token. It is not a credential:
/// handlers still validate the decoded position.
pub fn encode_page_token(position: &Value) -> String {
    base64url_encode(position.to_string().as_bytes())
}

/// Decodes a token produced by [`encode_page_token`].
pub fn decode_page_token(token: &str) -> Option<Value> {
    if token.len() > MAX_PAGE_TOKEN_BYTES {
        return None;
    }
    serde_json::from_slice(&base64url_decode(token)?).ok()
}

/// `200` page-mode list with `first`/`prev`/`next`/`last` links.
pub fn page_response(uri: &Uri, query: &PageQuery, total: u64, items: Vec<Value>) -> Response {
    let total_pages = total.div_ceil(u64::from(query.page_size));
    let page = u64::from(query.page);
    let mut links = vec![link(uri, "first", &[("page", "1".into())])];
    if page > 1 {
        links.push(link(uri, "prev", &[("page", (page - 1).to_string())]));
    }
    if page < total_pages {
        links.push(link(uri, "next", &[("page", (page + 1).to_string())]));
    }
    if total_pages > 0 {
        links.push(link(uri, "last", &[("page", total_pages.to_string())]));
    }
    with_link(
        Json(json!({
            "items": items,
            "page": query.page,
            "page_size": query.page_size,
            "total_size": total,
            "total_pages": total_pages,
        }))
        .into_response(),
        &links,
    )
}

/// `200` cursor-mode list; `next_page_token` and the `next` link appear only when more remain.
pub fn cursor_response(
    uri: &Uri,
    query: &CursorQuery,
    items: Vec<Value>,
    next_page_token: Option<String>,
) -> Response {
    let mut body = json!({ "items": items, "page_size": query.page_size });
    let mut links = Vec::new();
    if let Some(token) = next_page_token {
        links.push(link(uri, "next", &[("page_token", token.clone())]));
        body["next_page_token"] = Value::String(token);
    }
    with_link(Json(body).into_response(), &links)
}

/// Page-mode metadata for GraphQL lists: `XxxPage { items, pageInfo: OffsetPageInfo! }`.
#[cfg(feature = "graphql")]
#[derive(async_graphql::SimpleObject, Clone, Debug, PartialEq, Eq)]
pub struct OffsetPageInfo {
    pub page: u32,
    pub page_size: u32,
    pub total_count: u64,
    pub total_pages: u64,
    pub has_next_page: bool,
    pub has_previous_page: bool,
}

#[cfg(feature = "graphql")]
impl OffsetPageInfo {
    /// Bounds `page`/`pageSize` like REST and derives the neighbour flags.
    pub fn new(page: u32, page_size: u32, total_count: u64) -> Self {
        let page = page.clamp(1, MAX_PAGE);
        let page_size = bound_page_size(page_size);
        let total_pages = total_count.div_ceil(u64::from(page_size));
        Self {
            page,
            page_size,
            total_count,
            total_pages,
            has_next_page: u64::from(page) < total_pages,
            has_previous_page: page > 1,
        }
    }
}

fn with_link(mut response: Response, links: &[String]) -> Response {
    if let Ok(value) = HeaderValue::from_str(&links.join(", "))
        && !links.is_empty()
    {
        response.headers_mut().insert(header::LINK, value);
    }
    response
}

/// Rebuilds the request URI with replaced query parameters as an RFC 8288 link value.
fn link(uri: &Uri, rel: &str, replace: &[(&str, String)]) -> String {
    let mut pairs: Vec<(String, String)> = query_pairs(uri)
        .filter(|(key, _)| !replace.iter().any(|(name, _)| name == key))
        .collect();
    pairs.extend(
        replace
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone())),
    );
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    let query = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("<{}?{query}>; rel=\"{rel}\"", uri.path())
}

fn query_pairs(uri: &Uri) -> impl Iterator<Item = (String, String)> + '_ {
    uri.query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| input.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[index], escaped) {
            (_, Some(byte)) => {
                output.push(byte);
                index += 3;
                continue;
            }
            (b'+', None) => output.push(b' '),
            (byte, None) => output.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn percent_encode(input: &str) -> String {
    input
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(input: &[u8]) -> String {
    let mut output = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (index, byte)| {
            bits | u32::from(*byte) << (16 - 8 * index)
        });
        for index in 0..=chunk.len() {
            output.push(BASE64URL[(bits >> (18 - 6 * index) & 0x3f) as usize] as char);
        }
    }
    output
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    if input.len() % 4 == 1 {
        return None;
    }
    let mut output = Vec::with_capacity(input.len() * 3 / 4);
    for chunk in input.as_bytes().chunks(4) {
        let mut bits = 0u32;
        for (index, symbol) in chunk.iter().enumerate() {
            let value = BASE64URL.iter().position(|candidate| candidate == symbol)?;
            bits |= (value as u32) << (18 - 6 * index);
        }
        for index in 0..chunk.len() - 1 {
            output.push((bits >> (16 - 8 * index)) as u8);
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn split(response: Response) -> (axum::http::response::Parts, Value) {
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, 64 * 1024).await.expect("read body");
        (parts, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[test]
    fn queries_are_bounded_and_decoded() {
        let uri: Uri = "/items?page=0&page_size=500&order_by=created_at%20desc%2Cname"
            .parse()
            .expect("valid URI");
        let page = PageQuery::from_uri(&uri);
        assert_eq!((page.page, page.page_size), (1, MAX_PAGE_SIZE));
        assert_eq!(page.order_by, "created_at desc,name");
        assert_eq!(
            PageQuery::from_uri(&"/?page=3&page_size=20".parse().expect("URI")).offset(),
            40
        );
        let cursor = CursorQuery::from_uri(&"/?page_token=+&page_size=x".parse().expect("URI"));
        assert_eq!(
            (cursor.page_size, cursor.page_token),
            (DEFAULT_PAGE_SIZE, None)
        );
    }

    #[test]
    fn order_by_follows_aip_132_with_an_allow_list() {
        assert_eq!(
            parse_order_by("created_at desc, name", &["created_at", "name"]).expect("valid"),
            vec![
                Order {
                    column: "created_at".into(),
                    desc: true
                },
                Order {
                    column: "name".into(),
                    desc: false
                },
            ]
        );
        for expression in ["secret", "name sideways", "name asc desc", "name,"] {
            assert!(
                parse_order_by(expression, &["name"]).is_err(),
                "{expression}"
            );
        }
    }

    #[test]
    fn page_tokens_round_trip_and_reject_garbage() {
        for position in [json!({ "after": "42" }), json!([1]), json!("ab")] {
            let token = encode_page_token(&position);
            assert!(
                token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
            );
            assert_eq!(decode_page_token(&token), Some(position));
        }
        assert_eq!(decode_page_token("!!"), None);
        assert_eq!(decode_page_token("a"), None);
    }

    #[tokio::test]
    async fn page_lists_carry_totals_and_links() {
        let uri: Uri = "/api/v1/items?page=2&page_size=2&q=x".parse().expect("URI");
        let (parts, body) = split(page_response(
            &uri,
            &PageQuery::from_uri(&uri),
            5,
            vec![json!("c"), json!("d")],
        ))
        .await;
        assert_eq!(body["total_size"], 5);
        assert_eq!(body["total_pages"], 3);
        let link = parts.headers[header::LINK].to_str().expect("ASCII");
        for expected in [
            r#"</api/v1/items?page=1&page_size=2&q=x>; rel="first""#,
            r#"</api/v1/items?page=1&page_size=2&q=x>; rel="prev""#,
            r#"</api/v1/items?page=3&page_size=2&q=x>; rel="next""#,
            r#"</api/v1/items?page=3&page_size=2&q=x>; rel="last""#,
        ] {
            assert!(link.contains(expected), "{link}");
        }
        let empty: Uri = "/api/v1/items".parse().expect("URI");
        let (_, body) = split(page_response(
            &empty,
            &PageQuery::from_uri(&empty),
            0,
            Vec::new(),
        ))
        .await;
        assert_eq!(body["items"], json!([]));
    }

    #[tokio::test]
    async fn cursor_lists_link_the_next_page_only_when_more_remain() {
        let uri: Uri = "/api/v1/items?page_size=2".parse().expect("URI");
        let query = CursorQuery::from_uri(&uri);
        let (parts, body) = split(cursor_response(
            &uri,
            &query,
            vec![json!(1)],
            Some("abc".into()),
        ))
        .await;
        assert_eq!(body["next_page_token"], "abc");
        assert!(
            parts.headers[header::LINK]
                .to_str()
                .expect("ASCII")
                .contains("page_token=abc")
        );
        let (parts, body) = split(cursor_response(&uri, &query, vec![json!(1)], None)).await;
        assert!(body.get("next_page_token").is_none() && parts.headers.get(header::LINK).is_none());
    }

    #[tokio::test]
    async fn success_and_problem_shapes_follow_http_semantics() {
        let response = created(Some("/api/v1/items/1"), json!({ "id": "1" }));
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(response.headers()[header::LOCATION], "/api/v1/items/1");
        let response = no_content();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(
            to_bytes(response.into_body(), 1)
                .await
                .expect("empty")
                .is_empty()
        );
        let (parts, body) = split(problem(StatusCode::NOT_FOUND, "not_found")).await;
        assert_eq!(parts.headers[header::CONTENT_TYPE], PROBLEM_JSON);
        assert_eq!(
            body,
            json!({ "type": "about:blank", "title": "Not Found", "status": 404, "detail": "not_found", "code": "not_found" })
        );
    }

    #[cfg(feature = "graphql")]
    #[test]
    fn offset_page_info_derives_neighbours() {
        let info = OffsetPageInfo::new(2, 2, 5);
        assert_eq!(
            (info.total_pages, info.has_next_page, info.has_previous_page),
            (3, true, true)
        );
        assert_eq!(OffsetPageInfo::new(0, 0, 0).page_size, DEFAULT_PAGE_SIZE);
    }
}
