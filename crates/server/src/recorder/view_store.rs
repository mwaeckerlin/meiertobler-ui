//! The view of each user in the history database: the display level and the changes of the
//! overview against the default of that level. A row is named by the SHA-256 of the identity of
//! the sign-in (`device:<user>` or `oidc:<subject>`), so the key has a fixed length whatever the
//! name, and no name is stored.

use super::{Store, StoreError};
use sha2::Digest;
use sqlx::{AnyConnection, Row};

pub(super) const SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS user_view (user_key VARCHAR(64) NOT NULL PRIMARY KEY, view_level VARCHAR(16) NOT NULL, layout TEXT NOT NULL, changed_at BIGINT NOT NULL)";

/// The stored view of one user.
#[derive(Clone, Debug, PartialEq)]
pub struct UserView {
    pub level: String,
    /// The changes of the overview as JSON text.
    pub layout: String,
    pub changed_at: i64,
}

/// The key of the row of a user: the SHA-256 of the identity of the sign-in, in hexadecimal.
pub fn user_key(user: &str) -> String {
    crate::trust::hex(&sha2::Sha256::digest(user.as_bytes()))
}

impl Store {
    /// The stored view of a user; `None` before his first choice.
    pub async fn user_view(&self, identity: &str) -> Result<Option<UserView>, StoreError> {
        let row = statement!(self, "SELECT view_level, layout, changed_at FROM user_view WHERE user_key = ?")
            .bind(user_key(identity))
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| Ok::<_, sqlx::Error>(UserView { level: r.try_get(0)?, layout: r.try_get(1)?, changed_at: r.try_get(2)? })).transpose()?)
    }

    /// Replaces the view of a user within the transaction of a save.
    pub(super) async fn write_user_view(&self, connection: &mut AnyConnection, t: i64, identity: &str, level: &str, layout: &str) -> Result<(), StoreError> {
        let key = user_key(identity);
        statement!(self, "DELETE FROM user_view WHERE user_key = ?").bind(key.clone()).execute(&mut *connection).await?;
        statement!(self, "INSERT INTO user_view (user_key, view_level, layout, changed_at) VALUES (?, ?, ?, ?)")
            .bind(key)
            .bind(level.to_owned())
            .bind(layout.to_owned())
            .bind(t)
            .execute(&mut *connection)
            .await?;
        Ok(())
    }

    pub(super) async fn open_views(&self) -> Result<(), StoreError> {
        sqlx::query(SCHEMA).execute(&self.pool).await?;
        Ok(())
    }

    pub(super) async fn clear_views(&self) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM user_view").execute(&self.pool).await?;
        Ok(())
    }
}
