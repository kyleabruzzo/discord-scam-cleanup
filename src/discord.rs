use reqwest::{header, Client, Method, Response, StatusCode};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::sleep;

const API_BASE: &str = "https://discord.com/api/v9";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct User {
    pub id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Relationship {
    pub id: String,
    #[serde(rename = "type")]
    pub rel_type: u8,
    #[serde(default)]
    pub user_ignored: bool,
    pub user: Option<User>,
}

#[derive(Debug, Clone)]
pub struct OpenDmChannel {
    pub channel_id: String,
    pub recipient: User,
}

#[derive(Debug, Deserialize)]
struct DmChannel {
    id: String,
    #[serde(rename = "type")]
    channel_type: u8,
    #[serde(default)]
    recipients: Vec<User>,
}

#[derive(Debug, Serialize)]
struct CreateDmBody<'a> {
    recipient_id: &'a str,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Attachment {
    pub id: String,
    pub filename: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Embed {
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Message {
    pub id: String,
    pub author: User,
    pub content: String,
    pub timestamp: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub embeds: Vec<Embed>,
}

#[derive(Debug, Deserialize)]
struct RateLimitBody {
    retry_after: Option<f64>,
}

pub struct DiscordClient {
    http: Client,
    delay: Duration,
}

impl DiscordClient {
    pub fn new(token: &str, delay_ms: u64) -> Result<Self, String> {
        let mut headers = header::HeaderMap::new();
        let auth_val = header::HeaderValue::from_str(token.trim())
            .map_err(|e| format!("Invalid token header: {e}"))?;
        headers.insert(header::AUTHORIZATION, auth_val);
        headers.insert(header::USER_AGENT, header::HeaderValue::from_static(USER_AGENT));

        let http = Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        Ok(Self {
            http,
            delay: Duration::from_millis(delay_ms),
        })
    }

    async fn request_with_retry<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<Response, String> {
        let url = format!("{API_BASE}{path}");

        loop {
            let mut req = self.http.request(method.clone(), &url);
            if let Some(b) = body {
                req = req.json(b);
            }

            let resp = req
                .send()
                .await
                .map_err(|e| format!("Request failed ({method} {path}): {e}"))?;

            if resp.status() == StatusCode::TOO_MANY_REQUESTS {
                let header_wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<f64>().ok());

                let body_wait = resp
                    .json::<RateLimitBody>()
                    .await
                    .ok()
                    .and_then(|b| b.retry_after);

                let wait_secs = body_wait.or(header_wait).unwrap_or(5.0).max(0.5) + 0.3;
                sleep(Duration::from_secs_f64(wait_secs)).await;
                continue;
            }

            let remaining = resp
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok());

            let reset_after = resp
                .headers()
                .get("x-ratelimit-reset-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<f64>().ok());

            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(format!("HTTP {status} on {method} {path}: {text}"));
            }

            if remaining == Some(0) {
                if let Some(secs) = reset_after {
                    sleep(Duration::from_secs_f64(secs.max(0.1) + 0.15)).await;
                }
            }

            return Ok(resp);
        }
    }

    pub async fn pace(&self) {
        if !self.delay.is_zero() {
            sleep(self.delay).await;
        }
    }

    pub async fn get_me(&self) -> Result<User, String> {
        let resp = self
            .request_with_retry::<()>(Method::GET, "/users/@me", None)
            .await?;
        resp.json::<User>()
            .await
            .map_err(|e| format!("Failed to parse @me: {e}"))
    }

    pub async fn get_relationships(&self) -> Result<Vec<Relationship>, String> {
        let resp = self
            .request_with_retry::<()>(Method::GET, "/users/@me/relationships", None)
            .await?;
        resp.json::<Vec<Relationship>>()
            .await
            .map_err(|e| format!("Failed to parse relationships: {e}"))
    }

    pub async fn get_open_dms(&self) -> Result<Vec<OpenDmChannel>, String> {
        let resp = self
            .request_with_retry::<()>(Method::GET, "/users/@me/channels", None)
            .await?;
        let channels = resp
            .json::<Vec<DmChannel>>()
            .await
            .map_err(|e| format!("Failed to parse DM channels: {e}"))?;

        let mut list = Vec::new();
        for ch in channels {
            if ch.channel_type == 1 {
                if let Some(recipient) = ch.recipients.into_iter().next() {
                    list.push(OpenDmChannel {
                        channel_id: ch.id,
                        recipient,
                    });
                }
            }
        }
        Ok(list)
    }

    pub async fn open_dm(&self, user_id: &str) -> Result<String, String> {
        let body = CreateDmBody {
            recipient_id: user_id,
        };
        let resp = self
            .request_with_retry(Method::POST, "/users/@me/channels", Some(&body))
            .await?;
        let ch = resp
            .json::<DmChannel>()
            .await
            .map_err(|e| format!("Failed to parse opened DM: {e}"))?;
        Ok(ch.id)
    }

    pub async fn get_messages(&self, channel_id: &str, limit: u8) -> Result<Vec<Message>, String> {
        let path = format!("/channels/{channel_id}/messages?limit={}", limit.min(100));
        let resp = self
            .request_with_retry::<()>(Method::GET, &path, None)
            .await?;
        resp.json::<Vec<Message>>()
            .await
            .map_err(|e| format!("Failed to parse messages in {channel_id}: {e}"))
    }

    pub async fn delete_message(&self, channel_id: &str, message_id: &str) -> Result<(), String> {
        let path = format!("/channels/{channel_id}/messages/{message_id}");
        self.request_with_retry::<()>(Method::DELETE, &path, None)
            .await?;
        Ok(())
    }

    pub async fn unignore_user(&self, user_id: &str) -> Result<(), String> {
        let path = format!("/users/@me/relationships/{user_id}/ignore");
        self.request_with_retry::<()>(Method::DELETE, &path, None)
            .await?;
        Ok(())
    }
}
