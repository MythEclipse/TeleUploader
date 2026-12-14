//! Inertia's shared props.
//!
//! This is the framework's own Inertia integration, registered on the `web` group. It is
//! what makes the dashboard a set of server-rendered pages instead of a separate SPA
//! talking to a JSON API: each route handler renders a page component with the props it
//! needs, and this middleware supplies the data every page needs regardless of route.
//!
//! ## What is shared, and why each item is here
//!
//! * `auth` — who is signed in, whether they may write, and which tenants they belong to.
//!   The shell renders the account menu, the read-only badge and the org switcher from this,
//!   so it has to arrive with every page rather than being fetched separately.
//! * `flash` — the one-shot status message a redirect carries.
//! * `appName` — the application name, for the document title.
//!
//! ## Why the auth lookup is cheap
//!
//! `get_authenticated_caller` reads a cookie and does one indexed lookup on the session
//! digest; the membership list is only queried for a signed-in caller. A signed-out visitor
//! — the public home page — costs one cookie parse and nothing else.

use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::http::middleware::auth::get_authenticated_caller;
use crate::services::usage::organizations_for_user;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        // The registered section is `TeleUploaderSection`, whose `config` field carries the
        // validated `TeleUploaderConfig`. Asking for `TeleUploaderConfig` directly panics:
        // the container holds the section, not the inner value.
        let config = laravel::config()
            .section::<crate::config::teleuploader::TeleUploaderSection>()
            .config
            .clone()
            .ok_or_else(|| laravel::Error::msg("The application configuration is unavailable."))?;

        let caller = get_authenticated_caller(&config, request).await;

        // The organizations a signed-in caller belongs to. Resolved here, once, so no page
        // has to ask for it and the org switcher cannot disagree with the tenant the page
        // rendered.
        let organizations = match caller.as_ref().and_then(|caller| caller.user_id.as_deref()) {
            Some(user_id) => match user_id.parse::<uuid::Uuid>() {
                Ok(user_id) => organizations_for_user(user_id).await.unwrap_or_default(),
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };

        let auth = match &caller {
            Some(caller) => json!({
                "signedIn": true,
                "userId": caller.user_id,
                "email": caller.email,
                "name": caller.name,
                "canWrite": !organizations.is_empty(),
                "googleEnabled": config.is_google_auth_configured(),
                "organizations": organizations,
            }),
            None => json!({
                "signedIn": false,
                "canWrite": false,
                "googleEnabled": config.is_google_auth_configured(),
                "organizations": [],
            }),
        };

        // The CSRF token, for a form that posts from the client. Inertia sends the
        // `XSRF-TOKEN` cookie as a header on its own, so this prop exists for the
        // non-Inertia forms that a plain `fetch` submits.
        let csrf_token = request.session().map(|session| session.token()).unwrap_or_default();

        Ok(props! {
            appName => config.app_name.clone(),
            auth,
            csrfToken => csrf_token,
            flash => request
                .session()
                .ok()
                .and_then(|session| session.get::<serde_json::Value>("flash")),
        })
    }

    /// Render a framework error as the `Error` page instead of a bare HTML page.
    ///
    /// Without this a 404 on a deep link, or a 500 from a handler, would leave Inertia for a
    /// plain document and the next client-side navigation would reload the whole app.
    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
