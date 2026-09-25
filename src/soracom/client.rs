
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{debug, info};
use reqwest::header::{HeaderMap, HeaderValue};
use anyhow::{bail, Context, Result};
use bytes::Bytes;
use chrono::Utc;

use super::types::{
    AuthRequest, AuthResponse, BillingFetchResult, BillingSummaryResponseItem, Coverage,
    FileEntry, FileMetadataHeader, HarvestFilesBilling,
};

#[derive(Clone)]
struct CachedToken {
    api_key: String,
    token: String,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct SoracomClient {
    auth_key_id: String,
    auth_key: String,
    coverage: Coverage,
    http: reqwest::Client,
    token_cache: Arc<RwLock<Option<CachedToken>>>,
}

impl SoracomClient {
    pub fn new(auth_key_id: String, auth_key: String, coverage: Coverage) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .expect("Failed to build HTTP client");

        Self {
            auth_key_id,
            auth_key,
            coverage,
            http,
            token_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn get_auth_headers(&self) -> Result<(String, String)> {
        {
            let cache = self.token_cache.read().await;
            if let Some(cached) = &*cache {
                if Instant::now() < cached.expires_at {
                    return Ok((cached.api_key.clone(), cached.token.clone()));
                }
            }
        }

        let mut cache = self.token_cache.write().await;
        if let Some(cached) = &*cache {
            if Instant::now() < cached.expires_at {
                return Ok((cached.api_key.clone(), cached.token.clone()));
            }
        }

        debug!("Authenticating with SORACOM API (coverage: {:?})...", self.coverage);
        let url = format!("{}/auth", self.coverage.api_endpoint());
        let req = AuthRequest {
            auth_key_id: &self.auth_key_id,
            auth_key: &self.auth_key,
        };

        let resp = self.http.post(&url)
            .json(&req)
            .send()
            .await
            .context("Failed to send auth request to SORACOM")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            bail!("SORACOM auth failed with status {}: {}", status, err_text);
        }

        let auth_resp: AuthResponse = resp.json().await
            .context("Failed to parse SORACOM auth response")?;

        let expires_at = Instant::now() + Duration::from_secs(20 * 3600);
        *cache = Some(CachedToken {
            api_key: auth_resp.api_key.clone(),
            token: auth_resp.token.clone(),
            expires_at,
        });

        info!("Successfully authenticated with SORACOM API");
        Ok((auth_resp.api_key, auth_resp.token))
    }

    pub(crate) async fn build_auth_header_map(&self) -> Result<HeaderMap> {
        let (api_key, token) = self.get_auth_headers().await?;
        let mut headers = HeaderMap::new();
        headers.insert("X-Soracom-API-Key", HeaderValue::from_str(&api_key)?);
        headers.insert("X-Soracom-Token", HeaderValue::from_str(&token)?);
        Ok(headers)
    }

    #[allow(dead_code)]
    pub async fn list_files_page(
        &self,
        prefix: Option<&str>,
        limit: Option<u32>,
        last_evaluated_key: Option<&str>,
    ) -> Result<(Vec<FileEntry>, Option<String>)> {
        let url = format!("{}/files", self.coverage.api_endpoint());
        let mut query_params = Vec::new();
        query_params.push(("scope", "private".to_string()));

        let p_str = match prefix {
            Some(p) if !p.is_empty() => {
                if p.starts_with('/') {
                    p.to_string()
                } else {
                    format!("/{}", p)
                }
            }
            _ => "/".to_string(),
        };
        query_params.push(("prefix", p_str));

        if let Some(l) = limit {
            query_params.push(("limit", l.to_string()));
        }
        if let Some(lek) = last_evaluated_key {
            query_params.push(("last_evaluated_key", lek.to_string()));
        }

        let headers = self.build_auth_header_map().await?;
        let req = self.http.get(&url).headers(headers.clone()).query(&query_params);
        let mut resp = req.send().await.context("Failed to list files from Harvest Files")?;

        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!("Rate limit hit (429 Too Many Requests), waiting 1.5s before retry...");
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let retry_req = self.http.get(&url).headers(headers).query(&query_params);
            resp = retry_req.send().await.context("Failed to retry listing files from Harvest Files")?;
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            bail!("List files failed ({}): {}", status, err);
        }

        let next_key = resp.headers()
            .get("x-soracom-next-key")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let entries: Vec<FileEntry> = resp.json().await
            .context("Failed to parse Harvest Files file list")?;

        Ok((entries, next_key))
    }

    #[allow(dead_code)]
    pub async fn list_all_files(&self, prefix: Option<&str>) -> Result<Vec<FileEntry>> {
        let mut all_entries = Vec::new();
        let mut last_key: Option<String> = None;

        loop {
            let (entries, next_key) = self.list_files_page(prefix, Some(100), last_key.as_deref()).await?;
            all_entries.extend(entries);

            match next_key {
                Some(k) if !k.is_empty() => last_key = Some(k),
                _ => break,
            }
        }

        Ok(all_entries)
    }

    pub async fn list_directory_page(
        &self,
        dir_path: &str,
        limit: Option<u32>,
        last_evaluated_key: Option<&str>,
    ) -> Result<(Vec<FileEntry>, Option<String>)> {
        let clean = dir_path.trim().trim_matches('/');
        let url = if clean.is_empty() {
            format!("{}/files/private/", self.coverage.api_endpoint())
        } else {
            format!("{}/files/private/{}/", self.coverage.api_endpoint(), clean)
        };

        let mut query_params = Vec::new();
        if let Some(l) = limit {
            query_params.push(("limit", l.to_string()));
        }
        if let Some(lek) = last_evaluated_key {
            query_params.push(("last_evaluated_key", lek.to_string()));
        }

        let headers = self.build_auth_header_map().await?;
        let req = self.http.get(&url).headers(headers.clone()).query(&query_params);
        let mut resp = req.send().await.context("Failed to list directory from Harvest Files")?;

        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!("Rate limit hit (429 Too Many Requests), waiting 1.5s before retry...");
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let retry_req = self.http.get(&url).headers(headers).query(&query_params);
            resp = retry_req.send().await.context("Failed to retry listing directory from Harvest Files")?;
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            bail!("List directory failed ({}): {}", status, err);
        }

        let next_key = resp.headers()
            .get("x-soracom-next-key")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let entries: Vec<FileEntry> = resp.json().await
            .context("Failed to parse Harvest Files directory list")?;

        Ok((entries, next_key))
    }

    pub async fn list_directory(&self, dir_path: &str) -> Result<Vec<FileEntry>> {
        let mut all_entries = Vec::new();
        let mut last_key: Option<String> = None;

        loop {
            let (entries, next_key) = self.list_directory_page(dir_path, Some(100), last_key.as_deref()).await?;
            all_entries.extend(entries);

            match next_key {
                Some(k) if !k.is_empty() => last_key = Some(k),
                _ => break,
            }
        }

        Ok(all_entries)
    }

    pub async fn download_file(&self, path: &str) -> Result<Bytes> {
        let clean_path = path.trim_start_matches('/');
        let url = format!("{}/files/private/{}", self.coverage.api_endpoint(), clean_path);

        let headers = self.build_auth_header_map().await?;
        let resp = self.http.get(&url)
            .headers(headers)
            .send()
            .await
            .context("Failed to download file from Harvest Files")?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            bail!("File not found: {}", path);
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            bail!("Download failed ({}): {}", status, err);
        }

        let bytes = resp.bytes().await.context("Failed to read downloaded file body")?;
        Ok(bytes)
    }

    pub async fn get_file_metadata(&self, path: &str) -> Result<Option<FileMetadataHeader>> {
        let clean_path = path.trim_start_matches('/');
        let url = format!("{}/files/private/{}", self.coverage.api_endpoint(), clean_path);

        let headers = self.build_auth_header_map().await?;
        let resp = self.http.head(&url)
            .headers(headers)
            .send()
            .await
            .context("Failed to send HEAD request to Harvest Files")?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }

        if !resp.status().is_success() {
            let status = resp.status();
            bail!("HEAD metadata request failed ({}) for {}", status, path);
        }

        let content_length = resp.headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);

        let content_type = resp.headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        let etag = resp.headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"').to_string());

        Ok(Some(FileMetadataHeader {
            content_length,
            content_type,
            etag,
        }))
    }

    pub async fn upload_file(&self, path: &str, data: Vec<u8>, content_type: Option<&str>) -> Result<()> {
        let clean_path = path.trim_start_matches('/');
        let url = format!("{}/files/private/{}", self.coverage.api_endpoint(), clean_path);

        let mut headers = self.build_auth_header_map().await?;
        if let Some(ct) = content_type {
            if let Ok(v) = HeaderValue::from_str(ct) {
                headers.insert(reqwest::header::CONTENT_TYPE, v);
            }
        }

        let resp = self.http.put(&url)
            .headers(headers)
            .body(data)
            .send()
            .await
            .context("Failed to upload file to Harvest Files")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            bail!("Upload failed ({}): {}", status, err);
        }

        Ok(())
    }

    pub async fn delete_file(&self, path: &str) -> Result<()> {
        let clean_path = path.trim_start_matches('/');
        let url = format!("{}/files/private/{}", self.coverage.api_endpoint(), clean_path);

        let headers = self.build_auth_header_map().await?;
        let resp = self.http.delete(&url)
            .headers(headers)
            .send()
            .await
            .context("Failed to delete file from Harvest Files")?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            bail!("Delete failed ({}): {}", status, err);
        }

        Ok(())
    }

    /// 当月の Harvest Files 利用料金サマリーを取得
    pub async fn get_billing_summary_of_bill_items(&self) -> BillingFetchResult {
        let url = format!("{}/bills/summaries/bill_items", self.coverage.api_endpoint());

        let headers = match self.build_auth_header_map().await {
            Ok(h) => h,
            Err(e) => return BillingFetchResult::Error(format!("Auth failed: {:?}", e)),
        };

        let mut resp = match self.http.get(&url).headers(headers.clone()).send().await {
            Ok(r) => r,
            Err(e) => return BillingFetchResult::Error(format!("Request failed: {:?}", e)),
        };

        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            tracing::warn!("Rate limit hit on billing summary API, waiting 2s before retry...");
            tokio::time::sleep(Duration::from_millis(2000)).await;
            resp = match self.http.get(&url).headers(headers).send().await {
                Ok(r) => r,
                Err(e) => return BillingFetchResult::Error(format!("Retry request failed: {:?}", e)),
            };
        }

        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            // SAM 権限不足 (Billing:getBillingSummaryOfBillItems が許可されていない等)
            return BillingFetchResult::PermissionDenied;
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let err = resp.text().await.unwrap_or_default();
            return BillingFetchResult::Error(format!("API error ({}): {}", status, err));
        }

        let items: Vec<BillingSummaryResponseItem> = match resp.json().await {
            Ok(val) => val,
            Err(e) => return BillingFetchResult::Error(format!("Failed to parse JSON response: {:?}", e)),
        };

        let current_ym = Utc::now().format("%Y%m").to_string();
        let default_currency = match self.coverage {
            Coverage::Jp => "JPY".to_string(),
            Coverage::G => "USD".to_string(),
        };

        let target_item = items.into_iter().find(|item| item.year_month == current_ym);

        let mut store_charge = 0.0;
        let mut export_charge = 0.0;
        let mut currency = default_currency;

        if let Some(summary) = target_item {
            if !summary.currency.is_empty() {
                currency = summary.currency;
            }
            for entry in summary.cost_breakdown_list {
                if entry.bill_item_name == "soracomHarvestFilesStoreCharge" {
                    store_charge += entry.amount;
                } else if entry.bill_item_name == "soracomHarvestFilesExportCharge" {
                    export_charge += entry.amount;
                }
            }
        }

        let total_charge = store_charge + export_charge;

        BillingFetchResult::Success(HarvestFilesBilling {
            store_charge,
            export_charge,
            total_charge,
            currency,
            year_month: current_ym,
        })
    }
}

