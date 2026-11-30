use std::time::Duration;

use sye_core::{Feedback, FeedbackError};

use crate::tls::platform_tls_config;

const SEND_TIMEOUT: Duration = Duration::from_secs(10);

pub fn send_feedback(url: &str, feedback: &Feedback) -> Result<(), FeedbackError> {
    let body = serde_json::to_string(feedback).map_err(|_| FeedbackError::Failed)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(SEND_TIMEOUT))
        .tls_config(platform_tls_config())
        .build()
        .into();
    agent
        .post(url)
        .header("Content-Type", "application/json")
        .header(
            "User-Agent",
            format!("safe-your-eyes/{}", feedback.app_version),
        )
        .send(body)
        .map(|_| ())
        .map_err(|err| match err {
            ureq::Error::StatusCode(429) => FeedbackError::RateLimited,
            ureq::Error::StatusCode(400 | 413) => FeedbackError::Rejected,
            _ => FeedbackError::Failed,
        })
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn send_to_server(
        status: &'static str,
    ) -> Result<(Result<(), FeedbackError>, String), Box<dyn Error>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/feedback", listener.local_addr()?);
        let server = thread::spawn(move || -> std::io::Result<String> {
            let (stream, _) = listener.accept()?;
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line)?;
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                if line == "\r\n" {
                    break;
                }
                request.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body)?;
            request.push_str(&String::from_utf8_lossy(&body));
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
            Ok(request)
        });
        let feedback = Feedback::new("xin chào", "", "1.0.0", "vi").ok_or("invalid feedback")?;
        let sent = send_feedback(&url, &feedback);
        let request = server.join().map_err(|_| "server thread failed")??;
        Ok((sent, request))
    }

    #[test]
    fn posts_json_and_accepts_created() -> Result<(), Box<dyn Error>> {
        let (sent, request) = send_to_server("201 Created")?;
        assert_eq!(sent, Ok(()));
        assert!(request.starts_with("POST /feedback HTTP/1.1"));
        assert!(request.contains(r#""message":"xin chào","contact":null"#));
        Ok(())
    }

    #[test]
    fn reports_http_error_status() -> Result<(), Box<dyn Error>> {
        assert_eq!(
            send_to_server("429 Too Many Requests")?.0,
            Err(FeedbackError::RateLimited)
        );
        assert_eq!(
            send_to_server("400 Bad Request")?.0,
            Err(FeedbackError::Rejected)
        );
        Ok(())
    }
}
