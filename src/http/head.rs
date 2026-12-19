//! Server-side SEO and social metadata built with `laravel::head`.
//!
//! TeleUploader sets `serverHead: true` in `resources/js/app.tsx` and renders
//! `{{ inertia_head }}` in `resources/views/app.html`, so search crawlers,
//! Telegram, Discord, Slack, and X/Twitter receive complete metadata on the
//! initial HTML response while Inertia keeps the `<head>` in sync during
//! client-side navigation.

use laravel::head::schema::Thing;
use laravel::head::{Head, Icon, ImagePreview, ImageType, Media, OgImage, OgType, Robots, TwitterCard};

/// Site-wide default `<head>` metadata applied to every route and page.
pub fn default_head(app_name: &str, base_url: &str) -> Head {
    let description = "S3-compatible object storage backed by Telegram. Upload files, share direct links, and manage buckets with S3 keys.";

    let mut web_app = Thing::new("WebApplication")
        .set("name", app_name)
        .set("description", description)
        .set("applicationCategory", "UtilitiesApplication")
        .set("operatingSystem", "Any");

    let trimmed_url = base_url.trim().trim_end_matches('/');
    if !trimmed_url.is_empty() {
        web_app = web_app.set("url", trimmed_url);
    }

    Head::new()
        .title(app_name)
        .title_template(format!("%s · {app_name}"))
        .description(description)
        .application_name(app_name)
        .color_scheme("light dark")
        .theme_color_for(Media::Light, "#f9fafc")
        .theme_color_for(Media::Dark, "#0b0f14")
        .icon(Icon::new("/favicon.svg").mime(ImageType::Svg))
        .icon(
            Icon::new("/brand/favicon-32x32.png")
                .mime(ImageType::Png)
                .sizes("32x32"),
        )
        .icon(Icon::new("/favicon.ico").mime(ImageType::Ico).sizes("any"))
        .apple_touch_icon(Icon::new("/apple-touch-icon.png").sizes("180x180"))
        .manifest("/site.webmanifest")
        .og_type(OgType::Website)
        .og_site_name(app_name)
        .og_locale("en_US")
        .og_image(
            OgImage::new("/brand/og-image.png")
                .mime(ImageType::Png)
                .size(1200, 630)
                .alt(format!("{app_name} — S3-compatible object storage backed by Telegram")),
        )
        .twitter_card(TwitterCard::SummaryLargeImage)
        .schema(web_app)
}

/// Public home / file explorer (`GET /`).
pub fn home_head() -> Head {
    Head::new()
        .title("Shared Files")
        .description(
            "Browse publicly shared files or upload a file and get a direct share link — S3-compatible object storage backed by Telegram.",
        )
        .canonical()
        .robots([
            Robots::Index,
            Robots::Follow,
            Robots::MaxImagePreview(ImagePreview::Large),
        ])
}

/// Dedicated public uploader (`GET /upload`).
pub fn upload_head() -> Head {
    Head::new()
        .title("Upload Files")
        .description("Drop any file and get an instant direct download link. No account needed.")
        .canonical()
        .robots([
            Robots::Index,
            Robots::Follow,
            Robots::MaxImagePreview(ImagePreview::Large),
        ])
}

/// Sign-in page (`GET /app/login`).
pub fn login_head() -> Head {
    Head::new()
        .title("Sign In")
        .description("Sign in to manage storage buckets, view usage, and issue S3 credentials.")
        .hidden_from_robots()
}

/// Route-level default for authenticated workspace pages.
pub fn private_head() -> Head {
    Head::new().hidden_from_robots()
}

/// Organization dashboard (`GET /app/{orgSlug}/dashboard`).
pub fn dashboard_head(org_name: &str) -> Head {
    Head::new()
        .title(format!("{org_name} — Dashboard"))
        .description(format!("Storage usage, buckets, and S3 credentials for {org_name}."))
        .hidden_from_robots()
}

/// Bucket browser (`GET /app/{orgSlug}/b/{bucketName}`).
pub fn bucket_head(bucket_name: &str, prefix: &str) -> Head {
    let location = if prefix.is_empty() { "root" } else { prefix };
    Head::new()
        .title(format!("{bucket_name} — {location}"))
        .description(format!("Browse objects in bucket {bucket_name}."))
        .hidden_from_robots()
}

/// Default metadata for error pages.
pub fn error_head() -> Head {
    Head::new().hidden_from_robots()
}
