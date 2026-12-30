use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::test]
async fn start_embedded_server_initializes_data_dir_and_serves_health() {
    let dir = tempdir().expect("tempdir");
    let data_dir = dir.path().join("keepio-app-data");

    let (port, handle) = keepio_backend::start_embedded_server(data_dir.clone())
        .await
        .expect("embedded server should start");

    assert!(port > 0, "OS must assign a non-zero ephemeral port");
    assert!(
        data_dir.join("keepio.db").is_file(),
        "SQLite database should be created inside data_dir"
    );
    assert!(
        data_dir.join("thumbnails").is_dir(),
        "thumbnails directory should be created inside data_dir"
    );

    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to embedded server");
    let req = format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://tauri.localhost\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write HTTP request");

    let mut resp = String::new();
    stream
        .read_to_string(&mut resp)
        .await
        .expect("read HTTP response");

    assert!(
        resp.starts_with("HTTP/1.1 200 OK"),
        "expected 200 OK from /api/v1/health, got:\n{resp}"
    );
    assert!(
        resp.contains("access-control-allow-origin: http://tauri.localhost"),
        "expected Tauri Windows origin to be allowed in CORS headers, got:\n{resp}"
    );
    assert!(
        resp.contains("\"runtime_mode\":\"desktop\""),
        "expected desktop runtime_mode, got:\n{resp}"
    );

    handle.abort();
}
