//! Separate first-response and stream-idle deadlines; never replay a request.
use super::*;
use futures_util::{Stream, StreamExt};

pub(super) const FIRST_RESPONSE: Duration = Duration::from_secs(600);
pub(super) const STREAM_IDLE: Duration = Duration::from_secs(300);
pub(super) enum SendError {
    Transport(reqwest::Error),
    Timeout,
    Cancelled,
}
pub(super) async fn send(
    request: reqwest::RequestBuilder,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
) -> std::result::Result<reqwest::Response, SendError> {
    send_with_timeout(request, cancel, FIRST_RESPONSE).await
}
async fn send_with_timeout(
    request: reqwest::RequestBuilder,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
    first_response: Duration,
) -> std::result::Result<reqwest::Response, SendError> {
    if *cancel.borrow() {
        return Err(SendError::Cancelled);
    }
    tokio::select! {
        biased;
        _ = cancel.changed() => Err(SendError::Cancelled),
        result = tokio::time::timeout(first_response, request.send()) => match result {
            Ok(result) => result.map_err(SendError::Transport),
            Err(_) => Err(SendError::Timeout),
        }
    }
}
pub(super) async fn next<S>(stream: &mut S) -> Option<std::io::Result<axum::body::Bytes>>
where
    S: Stream<Item = std::result::Result<axum::body::Bytes, reqwest::Error>> + Unpin,
{
    next_with_timeout(stream, STREAM_IDLE).await
}
pub(super) fn body(
    response: reqwest::Response,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Body {
    Body::from_stream(async_stream::stream! {
        let mut stream = response.bytes_stream();
        loop {
            if *cancel.borrow() { break; }
            let chunk = tokio::select! {
                biased;
                _ = cancel.changed() => break,
                chunk = next(&mut stream) => chunk,
            };
            let Some(chunk) = chunk else { break; };
            let failed = chunk.is_err();
            yield chunk;
            if failed { break; }
        }
    })
}
async fn next_with_timeout<S>(
    stream: &mut S,
    idle: Duration,
) -> Option<std::io::Result<axum::body::Bytes>>
where
    S: Stream<Item = std::result::Result<axum::body::Bytes, reqwest::Error>> + Unpin,
{
    match tokio::time::timeout(idle, stream.next()).await {
        Ok(Some(Ok(bytes))) => Some(Ok(bytes)),
        Ok(Some(Err(_))) => Some(Err(std::io::Error::other("上游响应流中断，未自动重发请求"))),
        Ok(None) => None,
        Err(_) => Some(Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "等待上游响应数据超时，未自动重发请求",
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_response_deadline_and_already_cancelled_requests_are_distinct() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let hold = tokio::spawn(async move {
                let (_socket, _) = listener.accept().await.unwrap();
                std::future::pending::<()>().await;
            });
            let (stop, mut cancelled) = tokio::sync::watch::channel(false);
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            assert!(matches!(
                send_with_timeout(client.post(&url), &mut cancelled, Duration::from_millis(50))
                    .await,
                Err(SendError::Timeout)
            ));
            stop.send(true).unwrap();
            assert!(matches!(
                send(client.post(&url), &mut cancelled).await,
                Err(SendError::Cancelled)
            ));
            hold.abort();
        });
    }
    #[test]
    fn idle_deadline_does_not_turn_a_stalled_stream_into_eof() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let mut stream = futures_util::stream::pending();
            let result = next_with_timeout(&mut stream, Duration::from_millis(10))
                .await
                .unwrap();
            assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
            let mut stream =
                futures_util::stream::iter([Ok(axum::body::Bytes::from_static(b"data"))]);
            assert_eq!(
                next_with_timeout(&mut stream, Duration::from_secs(1))
                    .await
                    .unwrap()
                    .unwrap(),
                "data"
            );
            assert!(next_with_timeout(&mut stream, Duration::from_secs(1))
                .await
                .is_none());
        });
    }
}
