use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthRequest<'a> {
    pub auth_key_id: &'a str,
    pub auth_key: &'a str,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct AuthResponse {
    pub api_key: String,
    pub token: String,
    pub operator_id: Option<String>,
    pub user_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    #[serde(alias = "filePath")]
    pub path: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub is_directory: Option<bool>,
    pub content_length: Option<u64>,
    pub content_type: Option<String>,
    pub last_modified_time: Option<i64>,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMetadataHeader {
    pub content_length: u64,
    pub content_type: Option<String>,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Coverage {
    #[default]
    Jp,
    G,
}

impl Coverage {
    pub fn api_endpoint(&self) -> &'static str {
        match self {
            Coverage::Jp => "https://api.soracom.io/v1",
            Coverage::G => "https://g.api.soracom.io/v1",
        }
    }
}

/// GET /v1/bills/summaries/bill_items の各内訳項目
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingCostBreakdownItem {
    pub amount: f64,
    #[serde(default)]
    pub bill_item_category: Option<String>,
    pub bill_item_name: String,
}

/// GET /v1/bills/summaries/bill_items のレスポンス配列要素
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingSummaryResponseItem {
    #[serde(default)]
    pub cost_breakdown_list: Vec<BillingCostBreakdownItem>,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub updated_time: Option<i64>,
    pub year_month: String,
}

/// Harvest Files の集計課金額
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HarvestFilesBilling {
    /// 書き込み (保存) 料金 (soracomHarvestFilesStoreCharge)
    pub store_charge: f64,
    /// 読み出し料金 (soracomHarvestFilesExportCharge)
    pub export_charge: f64,
    /// 合計料金 (store + export)
    pub total_charge: f64,
    /// 通貨 (例: "JPY", "USD")
    pub currency: String,
    /// 対象年月 (UTC "YYYYMM")
    pub year_month: String,
}

/// 課金情報取得の結果
#[derive(Debug, Clone, PartialEq)]
pub enum BillingFetchResult {
    /// 取得成功
    Success(HarvestFilesBilling),
    /// SAM 権限不足 (403 Forbidden 等)
    PermissionDenied,
    /// その他エラー
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_billing_summary_of_bill_items() {
        let json_data = r#"
        [
          {
            "costBreakdownList": [
              {
                "amount": 250.0,
                "billItemCategory": "Harvest",
                "billItemName": "soracomHarvestFilesStoreCharge"
              },
              {
                "amount": 40.0,
                "billItemCategory": "Harvest",
                "billItemName": "soracomHarvestFilesExportCharge"
              },
              {
                "amount": 100.0,
                "billItemCategory": "Air",
                "billItemName": "basicCharge"
              }
            ],
            "currency": "JPY",
            "updatedTime": 1726387200000,
            "yearMonth": "202609"
          }
        ]
        "#;

        let items: Vec<BillingSummaryResponseItem> = serde_json::from_str(json_data).unwrap();
        assert_eq!(items.len(), 1);

        let item = &items[0];
        assert_eq!(item.year_month, "202609");
        assert_eq!(item.currency, "JPY");
        assert_eq!(item.cost_breakdown_list.len(), 3);

        let mut store = 0.0;
        let mut export = 0.0;
        for c in &item.cost_breakdown_list {
            if c.bill_item_name == "soracomHarvestFilesStoreCharge" {
                store += c.amount;
            } else if c.bill_item_name == "soracomHarvestFilesExportCharge" {
                export += c.amount;
            }
        }

        assert_eq!(store, 250.0);
        assert_eq!(export, 40.0);
        assert_eq!(store + export, 290.0);
    }
}


