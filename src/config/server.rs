//! Server binding.
//!
//! ## Why this section exists at all
//!
//! The framework's `Server` section reads `SERVER_PORT` and defaults to 8000. This service
//! has always been configured with `PORT` — the TypeScript version read it, the systemd unit
//! sets it, and every deployment document names it. Those two names disagreeing is not a
//! cosmetic mismatch: the first Rust deploy started on 8000 while the deploy's health probe
//! looked for the socket on the port the unit had configured, and the probe correctly
//! refused to call it a success.
//!
//! Rather than rename the operator-facing variable (which would silently break every
//! existing deployment), `PORT` is honoured as the fallback for `SERVER_PORT`. Precedence is
//! `SERVER_PORT`, then `PORT`, then the framework default — so an operator who sets the
//! framework's own name wins, and an existing `PORT=4000` keeps working.
//!
//! ## Why the fallback is applied here and not in the application config
//!
//! The bind address belongs to the server section: it is what the HTTP kernel reads when it
//! starts listening. Keeping it here means the application's own `TeleUploaderConfig` no
//! longer carries a `port` field that nothing reads — the exact dead configuration that let
//! this go unnoticed.

use laravel::config::server::Server;
use laravel::config::{self, Env};

#[config::section]
fn server(env: &Env) -> Server {
    let mut server = Server::from_env(env);

    // `SERVER_PORT` wins when set: it is the framework's own name, and an operator who
    // reaches for it is being explicit. `PORT` is the compatibility path.
    if env.get::<String>("SERVER_PORT").is_none()
        && let Some(port) = env.get::<u16>("PORT")
        && port > 0
    {
        server.port = port;
    }

    // An invalid `PORT` is refused by the application config's own validation, which runs
    // before the server binds and produces a message naming the variable. Falling back to
    // the default here would start a server on a port nobody asked for, which is worse than
    // refusing to start.

    server
}
