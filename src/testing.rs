//! Test support shared by the integration tests.
//!
//! The framework's own testing helpers (`acting_as`, `RefreshDatabase`, `assertStatus`) are
//! used directly; this module only adds what is specific to TeleUploader.

/// A configuration built from a lookup, so a test never needs a process-wide environment.
///
/// Every value is a literal a test can read and change, and none of them is a real
/// credential — the signing keys exist only to make the code paths runnable.
pub fn test_config() -> crate::config::TeleUploaderConfig {
    let values: &[(&str, &str)] = &[
        ("STORAGE_CHANNEL_ID", "-1001234567890"),
        ("BASE_URL", "http://localhost:4000"),
        ("DATABASE_URL", "postgres://localhost/teleuploader_test"),
        ("BOT_TOKENS", "123:test-token"),
        ("STATELESS_LINK_SECRET", "test-secret"),
        ("S3_ACCESS_KEY", "test-access-key"),
        ("S3_SECRET_KEY", "test-secret-key"),
        ("ADMIN_API_TOKEN", "test-admin-token"),
    ];

    crate::config::TeleUploaderConfig::from_lookup(|key| {
        values
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_owned())
    })
    .expect("the test configuration is complete")
}
