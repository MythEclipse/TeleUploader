use std::process::ExitCode;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    // `migrate` and `--help` run before the application is configured.
    //
    // The container is built eagerly from `TeleUploaderConfig`, which refuses to load
    // without STORAGE_CHANNEL_ID, BASE_URL and DATABASE_URL. A migration only needs the
    // database, and a deploy supplies it under bws-exec with the rest of the application
    // environment — but `--help` should not need a single variable, and a migration must
    // be runnable before the first bot token exists.
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("migrate") => {
            // `--sql-dir <path>`, read positionally after the subcommand.
            let sql_dir = args
                .iter()
                .position(|arg| arg == "--sql-dir")
                .and_then(|index| args.get(index + 1))
                .map(std::path::PathBuf::from);

            match app::migrate::run(sql_dir) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("migration failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--help" | "-h" | "help") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("teleuploader {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => app::configure().run(),
    }
}

fn print_help() {
    println!(
        "\
teleuploader {version}

An S3-compatible object store backed by Telegram.

USAGE:
    teleuploader              Start the HTTP server (reads the environment)
    teleuploader migrate      Apply the SQL in --sql-dir (default: ./sql)
    teleuploader --version    Print the version
    teleuploader --help       Print this message

ENVIRONMENT (required to serve):
    STORAGE_CHANNEL_ID        Telegram chat that holds uploaded files
    BASE_URL                  Public origin, used for OAuth and share links
    DATABASE_URL              PostgreSQL connection string
    BOT_TOKENS                Comma-separated bot tokens

ENVIRONMENT (optional):
    PORT                      Listen port (default 4000)
    ADMIN_API_TOKEN           Shared token for machine callers
    GOOGLE_CLIENT_ID          Enables Google sign-in when paired with the secret
    GOOGLE_CLIENT_SECRET
    S3_ACCESS_KEY             S3 credential for the bootstrap organization
    S3_SECRET_KEY
    WEB_DIST_PATH             Removed — the dashboard is Inertia, served from public/
    APP_BASE_PATH             Root the framework resolves public/, resources/ and storage/ from
    APP_NAME                  Name the shell and the document title render
    STATELESS_LINK_MAX_BYTES  Ceiling for a database-free download link (0 disables)
",
        version = env!("CARGO_PKG_VERSION")
    );
}
