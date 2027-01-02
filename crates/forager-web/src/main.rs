//! `forager-web`: start Forager and open it in the browser.
//!
//! - `forager-web` starts the background service when it does not run,
//!   serves Forager's pages on `127.0.0.1`, and opens a tab. When a Forager
//!   already runs, it opens a tab on that one instead and ends.
//! - `forager-web --no-browser` says which address to open instead, for a
//!   computer without a desktop; a start whose opener opens no browser says
//!   it too.
//! - `forager-web --service` is the background service, which the first
//!   form starts.
//! - `forager-web --version` prints the version, the one Preferences shows,
//!   and ends: it starts no service and opens no tab.
//! - `forager-web 'forager://hive/…'` opens Forager at the hive the link
//!   names, as the desktop hands a link of Forager's scheme to the program
//!   (`crate::link`).
//!
//! The pages are inside the released program (`crate::pages`).
//! `FORAGER_UI_DIR` names a folder with the built frontend to use instead; a
//! program built without the pages looks in `dist` in the current directory.
//! Both processes write the log under the XDG state dir (`crate::logging`),
//! where the Feedback page reads it from.

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Before the log too: asking for the version changes nothing.
    if args.iter().any(|a| a == "--version") {
        println!("Forager {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // Before anything else, so both this server process and the `--service`
    // process it spawns log somewhere a desktop launch can read.
    forager_web::logging::init();
    if args.iter().any(|a| a == "--service") {
        return forager_web::service::run();
    }
    // A link that names no hive is said so and nothing else happens: no
    // Forager is started and no tab opened for it.
    let hive = match forager_web::link::from_args(&args) {
        Ok(hive) => hive,
        Err(text) => {
            eprintln!("{text}");
            tracing::warn!("{text}");
            return Ok(());
        }
    };
    let browser = !args.iter().any(|a| a == "--no-browser");
    let ui = forager_web::pages::Pages::chosen(std::env::var_os("FORAGER_UI_DIR"));
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(forager_web::launch::start(ui, browser, hive))
}
