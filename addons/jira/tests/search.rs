//! The search against a fake Jira.

use jira::search::{self, Deployment, Env, Error, Settings, CACHE_ENTRIES};

#[derive(Default)]
struct Fake {
    token: Option<String>,
    status: u16,
    body: String,
    /// (url, authorization) of every request.
    requests: Vec<(String, String)>,
    cache: Option<String>,
    offline: bool,
}

impl Env for Fake {
    fn get(&mut self, url: &str, authorization: &str) -> Result<(u16, String), String> {
        self.requests.push((url.into(), authorization.into()));
        if self.offline {
            return Err("no route".into());
        }
        Ok((self.status, self.body.clone()))
    }

    fn token(&mut self) -> Result<Option<String>, String> {
        Ok(self.token.clone())
    }

    fn cache_get(&mut self) -> Option<String> {
        self.cache.clone()
    }

    fn cache_set(&mut self, value: &str) {
        self.cache = Some(value.into());
    }
}

const PICKER: &str = r#"{"sections":[
 {"id":"hs","issues":[{"key":"ABC-1","summary":"Fix <b>login</b>","summaryText":"Fix login"}]},
 {"id":"cs","issues":[{"key":"ABC-1","summaryText":"Fix login"},{"key":"ABC-2","summary":"<b>Log</b>in &amp; out"}]}
]}"#;

fn fake(body: &str) -> Fake {
    Fake {
        token: Some("tok".into()),
        status: 200,
        body: body.into(),
        ..Fake::default()
    }
}

fn cloud() -> Settings {
    Settings {
        base_url: "https://acme.atlassian.net/".into(),
        deployment: "auto".into(),
        email: "me@example.com".into(),
    }
}

fn server() -> Settings {
    Settings {
        base_url: " https://tools.example.com/jira/ ".into(),
        deployment: "auto".into(),
        email: String::new(),
    }
}

#[test]
fn text_goes_to_the_picker_with_cloud_sign_in() {
    let mut env = fake(PICKER);
    let found = search::search(&mut env, &cloud(), " log in&x=1 ").unwrap();
    assert_eq!(
        env.requests,
        [(
            "https://acme.atlassian.net/rest/api/3/issue/picker?query=log%20in%26x%3D1&currentJQL="
                .to_string(),
            // base64("me@example.com:tok")
            "Basic bWVAZXhhbXBsZS5jb206dG9r".to_string()
        )]
    );
    let found: Vec<_> = found
        .iter()
        .map(|o| (o.value.as_str(), o.label.as_str()))
        .collect();
    assert_eq!(found, [("ABC-1", "Fix login"), ("ABC-2", "Login & out")]);
}

#[test]
fn a_key_is_looked_up_on_data_center_under_the_context_path() {
    let mut env = fake(r#"{"key":"AB_2-17","fields":{"summary":"Release"}}"#);
    let found = search::search(&mut env, &server(), "ab_2-17").unwrap();
    assert_eq!(
        env.requests,
        [(
            "https://tools.example.com/jira/rest/api/2/issue/AB_2-17?fields=summary".to_string(),
            "Bearer tok".to_string()
        )]
    );
    assert_eq!(
        (found[0].value.as_str(), found[0].label.as_str()),
        ("AB_2-17", "Release")
    );
    // An unknown key is no result, not an error.
    let mut env = fake("{}");
    env.status = 404;
    assert!(search::search(&mut env, &server(), "ABC-999").unwrap().is_empty());
}

#[test]
fn keys_and_deployments_are_recognized() {
    assert_eq!(search::issue_key("abc-12").as_deref(), Some("ABC-12"));
    for no in ["a-1", "1A-2", "ABC-", "ABC-1x", "AB C-1", "ABC", "AB/..-1"] {
        assert_eq!(search::issue_key(no), None, "{no}");
    }
    use Deployment::{Cloud, DataCenter};
    assert_eq!(search::deployment("auto", "https://A.Atlassian.NET:443"), Cloud);
    assert_eq!(
        search::deployment("auto", "https://atlassian.net.example.com"),
        DataCenter
    );
    assert_eq!(
        search::deployment("auto", "https://example.com/x.atlassian.net"),
        DataCenter
    );
    assert_eq!(
        search::deployment("datacenter", "https://a.atlassian.net"),
        DataCenter
    );
    assert_eq!(search::deployment("cloud", "https://jira.example.com"), Cloud);
    for bad in [
        "",
        "jira.example.com",
        "ftp://x.y",
        "https://",
        "https://a@b.com",
        "https://a.com?x",
        "https://a b.com",
    ] {
        assert_eq!(search::base_url(bad), None, "{bad}");
    }
}

#[test]
fn nothing_happens_until_it_is_set_up() {
    let mut no_token = fake(PICKER);
    no_token.token = None;
    assert!(search::search(&mut no_token, &cloud(), "login")
        .unwrap()
        .is_empty());
    assert!(search::suggest(&mut no_token, &cloud(), "login")
        .unwrap()
        .is_empty());
    let mut env = fake(PICKER);
    let no_address = Settings::default();
    assert!(search::search(&mut env, &no_address, "login").unwrap().is_empty());
    let no_email = Settings {
        email: String::new(),
        ..cloud()
    };
    assert!(search::search(&mut env, &no_email, "login").unwrap().is_empty());
    assert!(search::search(&mut env, &cloud(), "  ").unwrap().is_empty());
    assert!(no_token.requests.is_empty() && env.requests.is_empty());
}

#[test]
fn a_refused_token_is_said_clearly() {
    for status in [401, 403] {
        let mut env = fake("");
        env.status = status;
        let error = search::search(&mut env, &cloud(), "login").unwrap_err();
        assert_eq!(error, Error::Refused(status, Deployment::Cloud));
        assert!(error.to_string().contains("API token"));
        let error = search::suggest(&mut env, &server(), "login").unwrap_err();
        assert!(error.to_string().contains("personal access token"));
        // Errors are not cached.
        assert!(env.cache.is_none());
    }
    let mut env = fake("<html>");
    assert_eq!(
        search::search(&mut env, &cloud(), "login"),
        Err(Error::Unexpected)
    );
    env.status = 500;
    assert_eq!(
        search::search(&mut env, &cloud(), "login"),
        Err(Error::Status(500))
    );
    env.offline = true;
    assert!(matches!(
        search::search(&mut env, &cloud(), "login"),
        Err(Error::Unreachable(_))
    ));
    // The quick switch stays quiet about those.
    assert!(search::suggest(&mut env, &cloud(), "login").unwrap().is_empty());
}

#[test]
fn suggestions_carry_the_issue() {
    let mut env = fake(PICKER);
    assert!(search::suggest(&mut env, &cloud(), "lo").unwrap().is_empty());
    let found = search::suggest(&mut env, &cloud(), "login").unwrap();
    assert_eq!(found[0].label, "ABC-1");
    assert_eq!(found[0].note, "Fix login");
    assert_eq!(found[0].fields["issue"].value, "ABC-1");
    assert_eq!(found[0].fields["issue"].label, "Fix login");
}

#[test]
fn results_are_cached_per_address_and_bounded() {
    let mut env = fake(PICKER);
    search::search(&mut env, &cloud(), "login").unwrap();
    search::search(&mut env, &cloud(), "login").unwrap();
    assert_eq!(env.requests.len(), 1);
    // Another address: asked again, the old results are gone.
    search::search(&mut env, &server(), "login").unwrap();
    assert_eq!(env.requests.len(), 2);
    search::search(&mut env, &cloud(), "login").unwrap();
    assert_eq!(env.requests.len(), 3);
    for i in 0..CACHE_ENTRIES {
        search::search(&mut env, &cloud(), &format!("query {i}")).unwrap();
    }
    let sent = env.requests.len();
    search::search(&mut env, &cloud(), "query 0").unwrap();
    assert_eq!(env.requests.len(), sent);
    // The oldest one left the cache.
    search::search(&mut env, &cloud(), "login").unwrap();
    assert_eq!(env.requests.len(), sent + 1);
    // Emptied by the tick.
    env.cache_set("");
    search::search(&mut env, &cloud(), "login").unwrap();
    assert_eq!(env.requests.len(), sent + 2);
}
