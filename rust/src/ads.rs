//! The sponsor panel on the home page: one ad, fetched by Allcords itself.
//!
//! The régie is EthicalAds, whose decision endpoint answers with JSON
//! (`/api/v1/decision/`), so the panel is drawn natively like the rest of the
//! shell instead of running the régie's JavaScript in a hidden page. Allcords
//! sends only its slot name, the publisher slug and a few topic keywords: never
//! an account, a name, a token, or anything about the user. The answer is cut
//! down here to the few strings the panel draws, so nothing the régie sends can
//! reach the page or run.
//!
//! The régie counts a view only when `view_url` is asked for, which the shell
//! does once the panel has really been on screen, and a click only through the
//! `link` address, opened in the user's own browser.

use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// The only advertising service reachable from here.
const HOST: &str = "server.ethicalads.io";
/// Where an ad is asked for.
const DECISION: &str = "https://server.ethicalads.io/api/v1/decision/";
/// Allcords' own site, which serves the encarts sold directly.
const SITE: &str = "allcords.com";
/// The encarts, changed without rebuilding or updating the app.
const SPONSORS: &str = "https://allcords.com/sponsors.json";
/// Where a view or a click is counted, so an encart can be billed.
const COUNT: &str = "https://allcords.com/api/ad";
/// The name of our slot, as the régie reports it.
const SLOT: &str = "allcords-home";
/// Topics asked for, so the ads stay in the trade of the people using Allcords.
const KEYWORDS: &str = "discord|gaming|developer-tools|open-source|privacy";
/// Largest answer read from the service.
const MAX_BODY: u64 = 64 * 1024;
/// Longest text kept from an ad: a long answer can never stretch the panel.
const MAX_TEXT: usize = 220;
/// Longest publisher slug accepted.
const MAX_SLUG: usize = 64;

/// The publisher slug the régie gave, empty until it is set.
static PUBLISHER: Mutex<String> = Mutex::new(String::new());

/// One ad, reduced to what the native panel draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ad {
    /// The one-line title, may be empty.
    pub headline: String,
    /// The ad itself.
    pub body: String,
    /// What the advertiser asks the reader to do, may be empty.
    pub call: String,
    /// Where a click goes.
    pub link: String,
    /// Shown under the ad so the destination is never a surprise.
    pub domain: String,
    /// Asked for once the panel has been seen, to count the view (régie).
    pub view_url: String,
    /// The encart's own name on Allcords' site, used to count it.
    pub id: String,
    /// True when someone paid for it: the card then says so.
    pub sponsored: bool,
}

/// An encart as the site lists it, with what decides when it is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub ad: Ad,
    /// Share of the showings, 1 by default.
    pub weight: u32,
    /// Window it may be shown in, "AAAA-MM-JJ", empty for no limit.
    pub from: String,
    pub until: String,
}

/// The ad on show, and whether its view has been counted.
static CURRENT: Mutex<Option<Ad>> = Mutex::new(None);
static SHOWN: Mutex<Option<std::time::Instant>> = Mutex::new(None);
static COUNTED: Mutex<bool> = Mutex::new(false);

/// The régie asks that an ad be on screen for a full second before it counts as
/// seen, so the shell says when it drew the panel and the view is counted on a
/// later paint. Counting late loses a view now and then; counting early would
/// break the régie's own rule, so this errs on the honest side.
const SEEN_AFTER: Duration = Duration::from_secs(1);

/// The ad the panel should draw, Allcords' own notice when the régie has none.
pub fn current() -> Option<Ad> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone().or_else(|| house())
}

/// Keep the régie's answer. `None` leaves the panel on Allcords' own notices.
pub fn remember(ad: Option<Ad>) {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = ad;
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *COUNTED.lock().unwrap_or_else(|e| e.into_inner()) = false;
}

/// Called by the shell each time the panel is painted: counts the view once the
/// panel has really been on screen long enough, and never more than once.
pub fn painted() {
    let mut counted = COUNTED.lock().unwrap_or_else(|e| e.into_inner());
    if *counted {
        return;
    }
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    match *shown {
        None => *shown = Some(std::time::Instant::now()),
        Some(first) if first.elapsed() >= SEEN_AFTER => {
            let ad = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
            *counted = true;
            match ad {
                Some(ad) if !ad.view_url.is_empty() => count_view(&ad.view_url),
                Some(ad) => count_ours(&ad.id, "view"),
                None => {}
            }
        }
        Some(_) => {}
    }
}

/// The notice built into the app, used only when the site cannot be reached:
/// the panel is never an empty box, and this one counts nothing with anyone.
pub fn house() -> Option<Ad> {
    let pick = crate::lang::pick;
    // One a day, so the panel is not the same notice for ever.
    let day = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() / 86_400)
        .unwrap_or(0) as usize;
    let notices = [
        (
            pick("Un proxy pour tous tes comptes", "A proxy for every account"),
            pick(
                "Règle une seule adresse depuis le bouton PROXY de l'accueil : elle sert à tous les profils.",
                "Set one address from the PROXY button on the home screen: every profile goes through it.",
            ),
            pick("Voir le guide", "Read the guide"),
            "https://allcords.com/",
        ),
        (
            pick("Rejoins le serveur Allcords", "Join the Allcords server"),
            pick(
                "Les nouveautés, l'aide et les retours de bug, avec les autres personnes qui utilisent Allcords.",
                "Releases, help and bug reports, with the other people using Allcords.",
            ),
            pick("Rejoindre", "Join"),
            "https://discord.gg/allcords",
        ),
        (
            pick("Corrige tes fautes avant l'envoi", "Fix your typos before sending"),
            pick(
                "Le plugin AutoCorrect est dans Paramètres › Allcords Settings › Plugins, bouton « Aa ».",
                "The AutoCorrect plugin is in Settings › Allcords Settings › Plugins, the \"Aa\" button.",
            ),
            pick("Comment faire", "How to"),
            "https://allcords.com/",
        ),
    ];
    let (headline, body, call, link) = notices[day % notices.len()].clone();
    Some(Ad {
        headline: headline.to_owned(),
        body: body.to_owned(),
        call: call.to_owned(),
        link: link.to_owned(),
        domain: String::new(),
        view_url: String::new(),
        id: String::new(),
        sponsored: false,
    })
}

/// A publisher slug as the régie writes them.
pub fn valid(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_SLUG
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Read the saved slug from `directory`. No file, or an unusable one, simply
/// means no régie: the panel then falls back to Allcords' own notices.
pub fn load(directory: &Path) {
    let file = directory.join("ads-publisher");
    let saved = std::fs::read_to_string(&file)
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| valid(text))
        .unwrap_or_default();
    *PUBLISHER.lock().unwrap_or_else(|e| e.into_inner()) = saved;
}

/// The slug in use, empty when no régie is set up.
pub fn publisher() -> String {
    PUBLISHER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The URL when it is an https address of `host` itself.
fn on(url: &str, host: &str) -> bool {
    if url.is_empty() || url.len() > 512 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    // No user info and no port: the host must be exactly the one expected.
    rest.split(['/', '?', '#']).next() == Some(host)
}

/// The URL when it is an https address of the advertising service.
pub fn allowed(url: &str) -> Option<&str> {
    on(url, HOST).then_some(url)
}

/// The URL when it is an https address of Allcords' own site.
pub fn ours(url: &str) -> Option<&str> {
    on(url, SITE).then_some(url)
}

/// Keep a string short, on a single line, and free of anything but text.
fn clean(value: Option<&serde_json::Value>) -> String {
    let mut text = String::new();
    for c in value.and_then(|v| v.as_str()).unwrap_or("").chars() {
        if text.chars().count() >= MAX_TEXT {
            break;
        }
        // Control characters, line breaks and the separators Windows text
        // drawing treats specially are dropped rather than escaped.
        if !c.is_control() && c != '\u{2028}' && c != '\u{2029}' {
            text.push(c);
        }
    }
    text.trim().to_owned()
}

/// The ad in the régie's answer. An empty object means it had nothing to show.
pub fn parse(text: &str) -> Option<Ad> {
    let answer: serde_json::Value = serde_json::from_str(text).ok()?;
    let copy = answer.get("copy");
    let body = {
        let content = clean(copy.and_then(|c| c.get("content")));
        // `body` is the ad stripped of its HTML, the next best thing.
        if content.is_empty() { clean(answer.get("body")) } else { content }
    };
    let link = clean(answer.get("link"));
    // Without text or a destination there is nothing to draw.
    if body.is_empty() || !link.starts_with("https://") {
        return None;
    }
    Some(Ad {
        headline: clean(copy.and_then(|c| c.get("headline"))),
        body,
        call: clean(copy.and_then(|c| c.get("cta"))),
        link,
        domain: clean(answer.get("link_domain")),
        view_url: allowed(&clean(answer.get("view_url"))).unwrap_or("").to_owned(),
        id: String::new(),
        sponsored: true,
    })
}

/// Read one encart of the site's list. `None` when it cannot be shown.
fn slot(value: &serde_json::Value, english: bool) -> Option<Slot> {
    let field = |name: &str| {
        // The English wording when the app is in English, the French one otherwise.
        let english = english.then(|| value.get(format!("{name}_en"))).flatten();
        clean(english.filter(|v| !v.as_str().unwrap_or("").is_empty()).or_else(|| value.get(name)))
    };
    let link = clean(value.get("link"));
    let body = field("body");
    // Without text or an https destination there is nothing to draw.
    if body.is_empty() || !link.starts_with("https://") {
        return None;
    }
    Some(Slot {
        ad: Ad {
            headline: field("headline"),
            body,
            call: field("call"),
            link,
            domain: clean(value.get("domain")),
            view_url: String::new(),
            id: clean(value.get("id")),
            sponsored: value.get("sponsored").and_then(|s| s.as_bool()).unwrap_or(false),
        },
        weight: value.get("weight").and_then(|w| w.as_u64()).unwrap_or(1).clamp(0, 1000) as u32,
        from: clean(value.get("from")),
        until: clean(value.get("until")),
    })
}

/// The encarts of the site that may be shown on `today` ("AAAA-MM-JJ").
pub fn sponsors(text: &str, today: &str, english: bool) -> Vec<Slot> {
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    answer
        .get("sponsors")
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|value| slot(value, english))
                .filter(|slot| slot.weight > 0)
                // Dates are written the same way round as they sort, so a plain
                // comparison of the text is enough.
                .filter(|slot| slot.from.is_empty() || slot.from.as_str() <= today)
                .filter(|slot| slot.until.is_empty() || slot.until.as_str() >= today)
                .collect()
        })
        .unwrap_or_default()
}

/// One encart out of the list, each shown in proportion to its weight.
pub fn pick(slots: &[Slot], seed: u64) -> Option<Ad> {
    let total: u64 = slots.iter().map(|slot| u64::from(slot.weight)).sum();
    if total == 0 {
        return None;
    }
    let mut step = seed % total;
    for slot in slots {
        let weight = u64::from(slot.weight);
        if step < weight {
            return Some(slot.ad.clone());
        }
        step -= weight;
    }
    None
}

/// Today, as the encarts write their dates.
fn today() -> String {
    // Days since 1970 turned into a date, which is all the comparison needs.
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    let (mut year, mut left) = (1970, days);
    loop {
        let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
        let length = if leap { 366 } else { 365 };
        if left < length {
            break;
        }
        left -= length;
        year += 1;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 1;
    for length in months {
        if left < length {
            break;
        }
        left -= length;
        month += 1;
    }
    format!("{year:04}-{month:02}-{:02}", left + 1)
}

/// The agent used for both calls: short, redirect-free, and nothing of the user.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("Allcords")
        .build()
        .into()
}

/// Ask Allcords' site for its encarts, then the régie if it has none. The
/// encarts sold directly come first: they are the ones that were paid for.
pub fn fetch() -> Option<Ad> {
    mine().or_else(regie)
}

/// One encart from the site's list, `None` when the list is empty or unreachable.
fn mine() -> Option<Ad> {
    let response = agent().get(ours(SPONSORS)?).call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut text = String::new();
    response.into_body().into_reader().take(MAX_BODY).read_to_string(&mut text).ok()?;
    let slots = sponsors(&text, &today(), crate::lang::english());
    // A different encart from one start to the next, so the showings spread
    // across the list instead of always falling on the same one.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos() as u64)
        .unwrap_or(0);
    pick(&slots, seed)
}

/// Ask the régie for one ad. `None` when no slug is set, when the service is
/// unreachable, or when it has nothing to show — all of them ordinary.
fn regie() -> Option<Ad> {
    let publisher = publisher();
    if !valid(&publisher) {
        return None;
    }
    let url = format!(
        "{DECISION}?publisher={publisher}&div_ids={SLOT}&ad_types=image-v1\
         &campaign_types=paid%7Ccommunity%7Chouse&keywords={}",
        KEYWORDS.replace('|', "%7C")
    );
    let response = agent().get(allowed(&url)?).call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut text = String::new();
    response.into_body().into_reader().take(MAX_BODY).read_to_string(&mut text).ok()?;
    parse(&text)
}

/// Tell the régie the ad was really seen. Anything else is left uncounted.
pub fn count_view(view_url: &str) {
    let Some(url) = allowed(view_url) else {
        return;
    };
    ask(url.to_owned());
}

/// Count a showing or a click of one of our own encarts, so it can be billed.
/// Only the encart's name travels: nothing about the person looking at it.
pub fn count_ours(id: &str, event: &str) {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect();
    if id.is_empty() {
        return;
    }
    if let Some(url) = ours(&format!("{COUNT}?id={id}&e={event}")) {
        ask(url.to_owned());
    }
}

/// Send a counting request without ever making the app wait for it.
fn ask(url: String) {
    std::thread::spawn(move || {
        let _ = agent().get(&url).call();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_advertising_service_is_allowed() {
        assert!(allowed("https://server.ethicalads.io/api/v1/decision/?publisher=a").is_some());
        assert!(allowed("http://server.ethicalads.io/api/v1/decision/").is_none());
        assert!(allowed("https://server.ethicalads.io.evil.example/x").is_none());
        assert!(allowed("https://user@server.ethicalads.io/x").is_none());
        assert!(allowed("https://server.ethicalads.io:8443/x").is_none());
        assert!(allowed("https://evil.example/?h=server.ethicalads.io").is_none());
        assert!(allowed("https://server.ethicalads.io/a b").is_none());
        assert!(allowed("").is_none());
    }

    #[test]
    fn only_a_real_slug_is_kept() {
        assert!(valid("allcords"));
        assert!(valid("all-cords_1"));
        assert!(!valid(""));
        assert!(!valid("all cords"));
        assert!(!valid("allcords/../x"));
        assert!(!valid(&"a".repeat(MAX_SLUG + 1)));
    }

    #[test]
    fn an_ad_is_reduced_to_what_the_panel_draws() {
        let answer = r#"{"id":"ad-1","copy":{"headline":"Un titre","content":"Le texte",
            "cta":"En savoir plus"},"link":"https://server.ethicalads.io/proxy/click/1/",
            "link_domain":"exemple.com","view_url":"https://server.ethicalads.io/proxy/view/1/",
            "nonce":"abc","campaign_type":"paid"}"#;
        let ad = parse(answer).unwrap();
        assert_eq!(ad.headline, "Un titre");
        assert_eq!(ad.body, "Le texte");
        assert_eq!(ad.call, "En savoir plus");
        assert_eq!(ad.domain, "exemple.com");
        assert!(ad.view_url.ends_with("/proxy/view/1/"));
        assert!(ad.sponsored);
    }

    #[test]
    fn nothing_to_show_is_not_an_ad() {
        // The régie answers with an empty object when it has no ad.
        assert!(parse("{}").is_none());
        assert!(parse("pas du json").is_none());
        // Text without a destination, and a destination that is not https.
        assert!(parse(r#"{"body":"Le texte"}"#).is_none());
        assert!(parse(r#"{"body":"Le texte","link":"javascript:alert(1)"}"#).is_none());
        // A view address elsewhere than the régie is dropped, the ad stays.
        let ad = parse(
            r#"{"body":"Le texte","link":"https://server.ethicalads.io/c/1/",
                "view_url":"https://evil.example/v/1/"}"#,
        )
        .unwrap();
        assert_eq!(ad.view_url, "");
    }

    const LIST: &str = r#"{"sponsors":[
        {"id":"un","body":"Premier","body_en":"First","link":"https://exemple.com/1","weight":3,
         "headline":"Titre","headline_en":"Title","sponsored":true,"domain":"exemple.com"},
        {"id":"deux","body":"Second","link":"https://exemple.com/2"},
        {"id":"fini","body":"Expiré","link":"https://exemple.com/3","until":"2020-01-01"},
        {"id":"futur","body":"Plus tard","link":"https://exemple.com/4","from":"2999-01-01"},
        {"id":"muet","body":"Jamais","link":"https://exemple.com/5","weight":0},
        {"id":"casse","body":"Sans lien"},
        {"id":"pasdhttps","body":"Texte","link":"http://exemple.com/6"}
    ]}"#;

    #[test]
    fn only_the_encarts_of_the_day_are_kept() {
        let slots = sponsors(LIST, "2026-12-20", false);
        let ids: Vec<&str> = slots.iter().map(|s| s.ad.id.as_str()).collect();
        // Expired, not started, silenced, link-less and non-https are all left out.
        assert_eq!(ids, ["un", "deux"]);
        assert_eq!(slots[0].weight, 3);
        assert_eq!(slots[1].weight, 1);
        assert!(slots[0].ad.sponsored);
        assert!(!slots[1].ad.sponsored);
        assert_eq!(slots[0].ad.domain, "exemple.com");
        // A date inside its window brings the expired one back, so three.
        assert_eq!(sponsors(LIST, "2019-06-01", false).len(), 3);
        assert!(sponsors("{}", "2026-12-20", false).is_empty());
        assert!(sponsors("pas du json", "2026-12-20", false).is_empty());
    }

    #[test]
    fn the_language_of_the_app_chooses_the_wording() {
        assert_eq!(sponsors(LIST, "2026-12-20", true)[0].ad.body, "First");
        assert_eq!(sponsors(LIST, "2026-12-20", true)[0].ad.headline, "Title");
        // No English wording: the French one is used rather than an empty card.
        assert_eq!(sponsors(LIST, "2026-12-20", true)[1].ad.body, "Second");
    }

    #[test]
    fn each_encart_is_shown_in_proportion_to_its_weight() {
        let slots = sponsors(LIST, "2026-12-20", false);
        // Weights 3 and 1: three turns out of four for the first.
        let shown: Vec<&str> = (0..4).map(|seed| pick(&slots, seed).unwrap().id).collect::<Vec<_>>()
            .iter().map(|id| if id == "un" { "un" } else { "deux" }).collect();
        assert_eq!(shown, ["un", "un", "un", "deux"]);
        assert!(pick(&[], 0).is_none());
    }

    #[test]
    fn today_is_written_the_way_the_encarts_are() {
        let today = today();
        assert_eq!(today.len(), 10);
        let (year, rest) = today.split_at(4);
        assert!(year.parse::<i32>().unwrap() >= 2026, "{today}");
        let month: u32 = rest[1..3].parse().unwrap();
        let day: u32 = rest[4..6].parse().unwrap();
        assert!((1..=12).contains(&month) && (1..=31).contains(&day), "{today}");
    }

    #[test]
    fn an_ad_can_never_stretch_or_break_the_panel() {
        let long = "a".repeat(MAX_TEXT + 80);
        let answer = format!(
            r#"{{"body":"{long}","link":"https://server.ethicalads.io/c/1/",
                "copy":{{"headline":"Un\u2028titre\ncoup\u00e9"}}}}"#
        );
        let ad = parse(&answer).unwrap();
        assert_eq!(ad.body.chars().count(), MAX_TEXT);
        assert_eq!(ad.headline, "Untitrecoupé");
    }
}
