use super::*;
use std::io::Read;

pub(super) const BODY_LIMIT: usize = 64 * 1024 * 1024;
const TOO_LARGE: &str =
    "请求正文超过 64 MiB 上限。请缩小图片或附件后重试；已有对话过大时，可新开对话继续。";
type BodyError = (u16, String);

pub(super) async fn read_body(body: Body) -> std::result::Result<axum::body::Bytes, BodyError> {
    to_bytes(body, BODY_LIMIT).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|cause| cause.is::<http_body_util::LengthLimitError>())
        {
            (413, TOO_LARGE.into())
        } else {
            (400, format!("读取请求正文失败：{error}"))
        }
    })
}

pub(super) async fn decode(request: Request) -> std::result::Result<Request, BodyError> {
    let Some(encoding) = request.headers().get("content-encoding") else {
        return Ok(request);
    };
    let encoding = encoding.to_str().unwrap_or("").trim().to_ascii_lowercase();
    if encoding == "identity" {
        return Ok(request);
    }
    if encoding != "zstd" {
        return Err((415, "不支持的请求压缩格式".into()));
    }
    let (mut parts, body) = request.into_parts();
    let bytes = read_body(body).await?;
    let decoded = expand(&bytes)?;
    parts.headers.remove("content-encoding");
    parts.headers.remove("content-length");
    Ok(Request::from_parts(parts, Body::from(decoded)))
}

fn expand(bytes: &[u8]) -> std::result::Result<Vec<u8>, BodyError> {
    let invalid = |_| (400, "无效 zstd 请求正文".to_string());
    let reader = zstd::stream::read::Decoder::new(bytes).map_err(invalid)?;
    let mut decoded = Vec::new();
    reader
        .take((BODY_LIMIT + 1) as u64)
        .read_to_end(&mut decoded)
        .map_err(invalid)?;
    if decoded.len() > BODY_LIMIT {
        return Err((413, TOO_LARGE.into()));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn identity_body_over_limit_returns_413() {
        let error = read_body(Body::from(vec![0; BODY_LIMIT + 1]))
            .await
            .unwrap_err();
        assert_eq!(error.0, 413);
    }

    #[test]
    fn bounded_zstd_body() {
        let body = br#"{"model":"fixture","input":"hello"}"#;
        assert_eq!(
            expand(&zstd::stream::encode_all(&body[..], 1).unwrap()).unwrap(),
            body
        );
        assert_eq!(expand(b"not zstd").unwrap_err().0, 400);
        let body = vec![0; BODY_LIMIT + 1];
        for size in [BODY_LIMIT, BODY_LIMIT + 1] {
            let compressed = zstd::stream::encode_all(&body[..size], 1).unwrap();
            assert_eq!(
                expand(&compressed).map(|b| b.len()).map_err(|e| e.0),
                if size == BODY_LIMIT {
                    Ok(size)
                } else {
                    Err(413)
                }
            );
        }
    }
}
