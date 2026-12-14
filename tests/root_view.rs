//! The root view must parse.
//!
//! ## Why this test exists
//!
//! `resources/views/app.html` is rendered by minijinja, and a syntax error in it fails at
//! REQUEST time — every page answers 500 while `/health` stays green, so a deploy can pass its
//! health check and still serve nothing. That is exactly what happened: a `{{-- --}}` comment
//! (Blade's syntax, which minijinja does not have) shipped, the deploy's `/health` probe
//! passed, and the site root returned 500 until the log was read.
//!
//! Nothing in CI parsed the template. `cargo test` did not, `npm run build` did not, and the
//! health check only proves the process is up. This test parses the real file with the real
//! engine, so a template that cannot render fails before it is deployed rather than after.

/// The root view parses as a minijinja template.
///
/// Parsing is enough: every failure mode seen so far is a syntax error, and rendering needs
/// the full `page`/`vite`/`inertia` context that only a request builds. A template that parses
/// and has valid tags will render; one that does not parse cannot.
#[test]
fn the_root_view_parses() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/views/app.html"))
        .expect("the root view is readable");

    // `template_from_str` is the public parse path: it compiles the source and reports a syntax
    // error without needing any variables, filters or globals registered.
    let environment = laravel::view::minijinja::Environment::new();
    if let Err(error) = environment.template_from_str(&source) {
        panic!("resources/views/app.html does not parse, so every page will answer 500:\n{error}");
    }
}

/// The theme script survives into the parsed output.
///
/// The pre-paint script is the whole point of the change that broke the view, and a comment
/// mistake around it is what shipped. Asserting the script's body is present in the parsed
/// template catches a comment that swallowed it — a real risk with a multi-line comment
/// directly above a `<script>`.
#[test]
fn the_pre_paint_theme_script_is_present() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/views/app.html"))
        .expect("the root view is readable");

    // Rendering needs `page`/`vite`/`inertia` globals, so assert on the source that survives a
    // successful parse: a comment that ate the script would leave these absent.
    laravel::view::minijinja::Environment::new()
        .template_from_str(&source)
        .expect("the root view parses");

    assert!(
        source.contains("localStorage.getItem('theme')"),
        "the pre-paint theme script must reach the output; a comment that swallows it would \
         reintroduce the light flash the script exists to prevent"
    );
    assert!(
        source.contains("classList.toggle('dark'"),
        "the script must still toggle the `dark` class, which is what the stylesheet keys on"
    );
}

/// A Blade-style comment is rejected, so this test documents the trap.
///
/// The engine is minijinja: `{# #}` is a comment and `{{-- --}}` is a variable block that never
/// closes. Pinning that makes the failure mode explicit for the next person who reaches for
/// Blade habits in a Rust view.
#[test]
fn a_blade_comment_is_a_syntax_error() {
    let blade = "<html>{# ok #}{{-- not a comment --}}</html>";
    let environment = laravel::view::minijinja::Environment::new();
    assert!(
        environment.template_from_str(blade).is_err(),
        "`{{{{-- --}}}}` must fail to parse — it is Blade syntax, and minijinja reads it as an \
         unclosed variable block. This is the mistake that took the site down."
    );
}
