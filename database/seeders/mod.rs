use laravel::db::seeder;

/// The default seeder intentionally creates nothing: accounts are provisioned by
/// Google sign-in, and the bootstrap organization and S3 credential come from
/// the environment (`S3_ACCESS_KEY` / `S3_SECRET_KEY`).
#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    Ok(())
}
