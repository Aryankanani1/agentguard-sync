//! A small typed client for the server, reusing the library's wire types.

use agentguard::model::{
    CommitRequest, CommitResponse, ConflictResponse, CreateRecordRequest, CreateRecordResponse,
    RecordView, StatsResponse,
};
use reqwest::StatusCode;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
}

/// The body is still read and parsed (so timing covers a full response), then dropped.
pub enum Outcome {
    Committed,
    Conflict,
}

impl Client {
    pub fn new(base: &str) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(1024)
            .tcp_nodelay(true)
            .build()?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_string(),
        })
    }

    pub async fn create(&self, body: &CreateRecordRequest) -> Result<CreateRecordResponse, Error> {
        let resp = self
            .http
            .post(format!("{}/records", self.base))
            .json(body)
            .send()
            .await?;
        expect(resp, StatusCode::CREATED).await
    }

    /// `fields`: comma-separated names to fetch, or empty for all.
    pub async fn get(&self, id: &str, fields: &str) -> Result<RecordView, Error> {
        let mut url = format!("{}/records/{id}", self.base);
        if !fields.is_empty() {
            url.push_str(&format!("?fields={fields}"));
        }
        expect(self.http.get(url).send().await?, StatusCode::OK).await
    }

    pub async fn commit(&self, id: &str, req: &CommitRequest) -> Result<Outcome, Error> {
        let resp = self
            .http
            .post(format!("{}/records/{id}/commit", self.base))
            .json(req)
            .send()
            .await?;
        match resp.status() {
            StatusCode::OK => {
                let _: CommitResponse = resp.json().await?;
                Ok(Outcome::Committed)
            }
            StatusCode::CONFLICT => {
                let _: ConflictResponse = resp.json().await?;
                Ok(Outcome::Conflict)
            }
            status => Err(format!(
                "commit: HTTP {status}: {}",
                resp.text().await.unwrap_or_default()
            )
            .into()),
        }
    }

    pub async fn stats(&self) -> Result<StatsResponse, Error> {
        expect(
            self.http.get(format!("{}/stats", self.base)).send().await?,
            StatusCode::OK,
        )
        .await
    }
}

async fn expect<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    want: StatusCode,
) -> Result<T, Error> {
    if resp.status() != want {
        let status = resp.status();
        return Err(format!("HTTP {status}: {}", resp.text().await.unwrap_or_default()).into());
    }
    Ok(resp.json().await?)
}
