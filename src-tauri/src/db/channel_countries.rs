//! The country each channel names on its About panel, looked up once and kept for months: channels
//! rarely move.

use std::collections::{HashMap, HashSet};

use sqlx::SqlitePool;

use crate::errors::AppResult;

const KEEP_MS: i64 = 180 * 86_400_000;

/// Keeps what `channel_id` names as its country, `None` when it names none.
pub async fn record(
    pool: &SqlitePool,
    channel_id: &str,
    country: Option<&str>,
    now_ms: i64,
) -> AppResult<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO channel_countries (channel_id, country, checked_at) VALUES (?, ?, ?)",
    )
    .bind(channel_id)
    .bind(country)
    .bind(now_ms)
    .execute(pool)
    .await?;
    Ok(())
}

/// Every channel looked up in the last months, with the country it named.
pub async fn all(pool: &SqlitePool, now_ms: i64) -> AppResult<HashMap<String, Option<String>>> {
    let rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT channel_id, country FROM channel_countries WHERE checked_at > ?")
            .bind(now_ms.saturating_sub(KEEP_MS))
            .fetch_all(pool)
            .await?;
    Ok(rows.into_iter().collect())
}

/// Which of `ids` were looked up in the last months.
pub async fn checked_among(
    pool: &SqlitePool,
    ids: &[String],
    now_ms: i64,
) -> AppResult<HashSet<String>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT channel_id FROM channel_countries WHERE checked_at > ? AND channel_id IN (SELECT value FROM json_each(?))",
    )
    .bind(now_ms.saturating_sub(KEEP_MS))
    .bind(serde_json::to_string(ids).unwrap_or_default())
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_country_is_kept_until_it_is_old() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        record(&pool, "old", Some("India"), 0).await.unwrap();
        record(&pool, "fr", Some("France"), 5).await.unwrap();
        record(&pool, "none", None, 5).await.unwrap();
        let known = all(&pool, KEEP_MS + 1).await.unwrap();
        assert_eq!(
            known,
            HashMap::from([("fr".into(), Some("France".into())), ("none".into(), None)])
        );
        let ids = ["old", "fr", "none", "new"].map(String::from);
        let checked = checked_among(&pool, &ids, KEEP_MS + 1).await.unwrap();
        assert_eq!(checked, HashSet::from(["fr".into(), "none".into()]));
    }
}
