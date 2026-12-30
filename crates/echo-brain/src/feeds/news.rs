//! RSS/Atom parsing and language-specific sources, without a scheduler.
use super::{invalid, pick, Result};
use crate::http::HttpClient;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeedSource {
    pub name: String,
    pub url: String,
}
pub fn sources(category: &str, lang: &str) -> Vec<FeedSource> {
    let uk = super::language(lang) == "uk";
    let category = category.trim().to_lowercase();
    let values: &[(&str, &str)] = match (uk, category.as_str()) {
        (true, "it") => &[
            ("Mezha.Media", "https://mezha.media/feed/"),
            ("ITC.ua", "https://itc.ua/ua/feed/"),
            ("DOU", "https://dou.ua/feed/"),
        ],
        (true, "ai") => {
            &[("OpenAI", "https://openai.com/news/rss.xml"), ("Mezha AI", "https://mezha.media/tag/ai/feed/")]
        }
        (_, "ua") => &[
            ("BBC Україна", "https://feeds.bbci.co.uk/ukrainian/rss.xml"),
            ("Українська Правда", "https://www.pravda.com.ua/rss/"),
            ("Суспільне Новини", "https://suspilne.media/rss/ukr/"),
        ],
        (true, "science") => &[
            ("Universe Space Tech", "https://universemagazine.com/feed/"),
            ("ScienceAlert", "https://www.sciencealert.com/feed"),
        ],
        (true, "business") => &[("Економічна Правда", "https://www.epravda.com.ua/rss/")],
        (true, "gaming") => &[("PlayUA", "https://playua.net/feed/"), ("GameDev DOU", "https://gamedev.dou.ua/feed/")],
        (false, "it") => &[
            ("The Verge", "https://www.theverge.com/rss/index.xml"),
            ("Ars Technica", "https://feeds.arstechnica.com/arstechnica/index"),
            ("Hacker News", "https://hnrss.org/frontpage"),
        ],
        (false, "ai") => &[
            ("OpenAI", "https://openai.com/news/rss.xml"),
            ("MIT Tech Review AI", "https://www.technologyreview.com/topic/artificial-intelligence/feed"),
        ],
        (false, "world") => &[
            ("BBC World", "https://feeds.bbci.co.uk/news/world/rss.xml"),
            ("NPR News", "https://feeds.npr.org/1001/rss.xml"),
        ],
        (false, "science") => &[
            ("ScienceAlert", "https://www.sciencealert.com/feed"),
            ("NASA", "https://www.nasa.gov/rss/dyn/breaking_news.rss"),
        ],
        (false, "business") => &[
            ("BBC Business", "https://feeds.bbci.co.uk/news/business/rss.xml"),
            ("CNBC Tech", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=19854910"),
        ],
        (false, "gaming") => &[("PC Gamer", "https://www.pcgamer.com/rss/"), ("IGN", "https://feeds.ign.com/ign/all")],
        _ => return sources("it", if uk { "uk" } else { "en" }),
    };
    values.iter().map(|(n, u)| FeedSource { name: (*n).into(), url: (*u).into() }).collect()
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Article {
    pub id: String,
    pub title: String,
    pub link: String,
    pub description: String,
    pub pub_date: String,
    pub source: String,
    pub image_url: String,
    pub category: String,
}
/// The shared client exposes JSON GET only. Its owner must provide a raw GET
/// adapter; this boundary avoids bypassing that client or using POST for RSS.
pub trait RawGet {
    fn get(&self, client: &HttpClient, url: &str) -> Result<Vec<u8>>;
}
pub fn fetch_source(
    client: &HttpClient,
    raw: &impl RawGet,
    source: &FeedSource,
    category: &str,
    lang: &str,
    now: i64,
) -> Result<Vec<Article>> {
    parse_feed(&raw.get(client, &source.url)?, &source.name, category, lang, now)
}
pub fn fetch_news(
    client: &HttpClient,
    raw: &impl RawGet,
    list: &[FeedSource],
    category: &str,
    lang: &str,
    now: i64,
) -> Result<Vec<Article>> {
    let mut all = Vec::new();
    for source in list {
        if let Ok(mut items) = fetch_source(client, raw, source, category, lang, now) {
            all.append(&mut items);
        }
    }
    if all.is_empty() {
        return Err(invalid("news unavailable"));
    }
    Ok(all)
}
fn entities(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|i| *i < 32) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "rsquo" => Some('’'),
            "lsquo" => Some('‘'),
            "rdquo" => Some('”'),
            "ldquo" => Some('“'),
            _ => entity
                .strip_prefix("#x")
                .and_then(|s| u32::from_str_radix(s, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|s| s.parse().ok()))
                .and_then(char::from_u32),
        };
        if let Some(c) = decoded {
            out.push(c);
        } else {
            out.push_str(&rest[..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
pub fn clean_html(text: &str) -> String {
    let mut clean = String::new();
    let mut tag = false;
    for c in text.chars() {
        if c == '<' {
            tag = true;
        } else if c == '>' {
            tag = false;
        } else if !tag {
            clean.push(c);
        }
    }
    let mut clean = entities(&clean).trim().replace('\n', " ");
    while clean.contains("  ") {
        clean = clean.replace("  ", " ");
    }
    if clean.len() > 280 {
        let mut end = 277;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean.push_str("...");
    }
    clean
}
pub fn extract_image(text: &str) -> String {
    let Some(start) = text.find("<img") else {
        return String::new();
    };
    let Some(end) = text[start..].find('>') else {
        return String::new();
    };
    attrs(&text[start + 4..start + end]).into_iter().find(|(k, _)| k == "src").map(|(_, v)| v).unwrap_or_default()
}
fn attrs(mut text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while !text.trim().is_empty() {
        text = text.trim_start();
        let Some(eq) = text.find('=') else {
            break;
        };
        let name = text[..eq].trim();
        if name.contains(char::is_whitespace) {
            break;
        }
        text = text[eq + 1..].trim_start();
        let Some(quote) = text.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        text = &text[1..];
        let Some(end) = text.find(quote) else {
            break;
        };
        out.push((name.into(), entities(&text[..end])));
        text = &text[end + 1..];
    }
    out
}
#[derive(Default)]
struct Node {
    name: String,
    text: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}
impl Node {
    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|c| c.name == name)
    }
    fn value(&self, name: &str) -> String {
        self.child(name).map(|n| n.text.clone()).unwrap_or_default()
    }
    fn attr(&self, name: &str) -> String {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }
}
// Restricted RSS/Atom reader: DTDs and external entities are unsupported. Bounds
// limit memory and nesting while avoiding an additional dependency.
fn xml(text: &str) -> Result<Node> {
    if text.len() > 4 * 1024 * 1024 {
        return Err(invalid("feed too large"));
    }
    let mut stack = vec![Node::default()];
    let mut rest = text.trim_start_matches('\u{feff}');
    while !rest.is_empty() {
        if rest.starts_with("<!--") {
            let end = rest.find("-->").ok_or_else(|| invalid("unclosed XML comment"))?;
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest.find("?>").ok_or_else(|| invalid("unclosed XML instruction"))?;
            rest = &rest[end + 2..];
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").ok_or_else(|| invalid("unclosed CDATA"))?;
            if let Some(node) = stack.last_mut() {
                node.text.push_str(&rest[9..end]);
            }
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<!") {
            return Err(invalid("XML declarations are unsupported"));
        }
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            if let Some(node) = stack.last_mut() {
                node.text.push_str(&entities(&rest[..end]));
            }
            rest = &rest[end..];
            continue;
        }
        let mut quote = None;
        let mut end = None;
        for (i, c) in rest.char_indices().skip(1) {
            match (c, quote) {
                ('"' | '\'', None) => quote = Some(c),
                (c, Some(q)) if c == q => quote = None,
                ('>', None) => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let end = end.ok_or_else(|| invalid("unclosed XML tag"))?;
        let tag = rest[1..end].trim();
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            if stack.len() < 2 {
                return Err(invalid("unexpected XML close"));
            }
            let node = stack.pop().ok_or_else(|| invalid("missing XML node"))?;
            if node.name != name.trim().rsplit(':').next().unwrap_or("") {
                return Err(invalid("mismatched XML tag"));
            }
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node);
            }
        } else {
            let closed = tag.ends_with('/');
            let tag = tag.trim_end_matches('/').trim_end();
            let end = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let name = tag[..end].rsplit(':').next().unwrap_or("");
            if name.is_empty() {
                return Err(invalid("empty XML tag"));
            }
            let node = Node { name: name.into(), attrs: attrs(&tag[end..]), ..Node::default() };
            if closed {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                }
            } else {
                if stack.len() >= 64 {
                    return Err(invalid("XML too deep"));
                }
                stack.push(node);
            }
        }
    }
    if stack.len() != 1 {
        return Err(invalid("unclosed XML element"));
    }
    let mut root = stack.pop().ok_or_else(|| invalid("missing XML document"))?;
    if root.children.len() != 1 {
        return Err(invalid("expected one XML root"));
    }
    Ok(root.children.remove(0))
}
pub fn parse_feed(bytes: &[u8], source: &str, category: &str, lang: &str, now: i64) -> Result<Vec<Article>> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("feed is not UTF-8"))?;
    let root = xml(text)?;
    let atom = root.name == "feed";
    let parent = if atom { &root } else { root.child("channel").ok_or_else(|| invalid("missing RSS channel"))? };
    let mut out = Vec::new();
    for (i, item) in
        parent.children.iter().filter(|c| c.name == if atom { "entry" } else { "item" }).take(15).enumerate()
    {
        let link = if atom {
            item.children
                .iter()
                .find(|c| c.name == "link" && (c.attr("rel").is_empty() || c.attr("rel") == "alternate"))
                .map(|c| c.attr("href"))
                .unwrap_or_default()
        } else {
            item.value("link").trim().into()
        };
        if !atom && link.is_empty() {
            continue;
        }
        let desc = if atom {
            let summary = item.value("summary");
            if summary.is_empty() {
                item.value("content")
            } else {
                summary
            }
        } else {
            item.value("description")
        };
        let image = if let Some(e) = item.child("enclosure").filter(|n| n.attr("type").starts_with("image")) {
            e.attr("url")
        } else if let Some(e) = item.child("thumbnail") {
            e.attr("url")
        } else {
            extract_image(&desc)
        };
        let raw_date = item.value(if atom { "updated" } else { "pubDate" });
        out.push(Article {
            id: format!("{source}-{}{i}", if atom { "atom-" } else { "" }),
            title: entities(item.value("title").trim()),
            link,
            description: clean_html(&desc),
            pub_date: format_pub_date(&raw_date, lang, now),
            source: source.into(),
            image_url: image,
            category: category.into(),
        });
    }
    Ok(out)
}
/// Injected clock keeps relative labels deterministic.
pub fn format_pub_date(raw: &str, lang: &str, now: i64) -> String {
    let raw = raw.trim();
    let Some((epoch, month, day, hour, minute)) = parse_date(raw) else {
        return raw.into();
    };
    let diff = now.saturating_sub(epoch);
    if (0..3600).contains(&diff) {
        let minutes = diff / 60;
        if minutes <= 1 {
            return pick(lang, "just now", "щойно").into();
        }
        return if super::language(lang) == "uk" {
            format!("{minutes} хв тому")
        } else {
            format!("{minutes}m ago")
        };
    }
    if (0..86400).contains(&diff) {
        let hours = diff / 3600;
        return if super::language(lang) == "uk" {
            format!("{hours} год тому")
        } else {
            format!("{hours}h ago")
        };
    }
    format!("{day:02}.{month:02} {hour:02}:{minute:02}")
}
fn parse_date(raw: &str) -> Option<(i64, i64, i64, i64, i64)> {
    let (year, month, day, time, zone) = if raw.as_bytes().get(4) == Some(&b'-') {
        let (date, time) = raw.split_once('T')?;
        let d: Vec<_> = date.split('-').collect();
        if d.len() != 3 {
            return None;
        }
        let boundary = time.find(['Z', '+', '-']).unwrap_or(time.len());
        (
            d[0].parse::<i64>().ok()?,
            d[1].parse::<i64>().ok()?,
            d[2].parse::<i64>().ok()?,
            &time[..boundary],
            &time[boundary..],
        )
    } else {
        let raw = raw.split_once(',').map(|(_, r)| r).unwrap_or(raw);
        let fields: Vec<_> = raw.split_whitespace().collect();
        if fields.len() != 5 {
            return None;
        }
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
            .iter()
            .position(|m| m.eq_ignore_ascii_case(fields[1]))? as i64
            + 1;
        let mut year = fields[2].parse::<i64>().ok()?;
        if year < 100 {
            year += if year >= 69 { 1900 } else { 2000 };
        }
        (year, month, fields[0].parse::<i64>().ok()?, fields[3], fields[4])
    };
    let t: Vec<_> = time.split(':').collect();
    if t.len() < 2 {
        return None;
    }
    let hour = t[0].parse::<i64>().ok()?;
    let minute = t[1].parse::<i64>().ok()?;
    let second = t.get(2).and_then(|s| s.split('.').next()).unwrap_or("0").parse::<i64>().ok()?;
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..61).contains(&second)
    {
        return None;
    }
    let offset = if ["Z", "GMT", "UTC", "UT", ""].contains(&zone) {
        0
    } else {
        let sign = if zone.starts_with('-') {
            -1
        } else if zone.starts_with('+') {
            1
        } else {
            return None;
        };
        let digits = zone[1..].replace(':', "");
        if digits.len() != 4 || !digits.is_ascii() {
            return None;
        }
        let h = digits[..2].parse::<i64>().ok()?;
        let m = digits[2..].parse::<i64>().ok()?;
        if h > 23 || m > 59 {
            return None;
        }
        sign * (h * 3600 + m * 60)
    };
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + hour * 3600 + minute * 60 + second - offset, month, day, hour, minute))
}

pub(crate) fn provider_date(raw: &str) -> Option<String> {
    let (_, month, day, _, _) = parse_date(raw)?;
    let year = if raw.as_bytes().get(4) == Some(&b'-') {
        raw.get(..4)?.parse::<u32>().ok()?
    } else {
        let fields: Vec<_> = raw.split_once(',').map(|(_, r)| r).unwrap_or(raw).split_whitespace().collect();
        let y = fields.get(2)?.parse::<u32>().ok()?;
        if y < 100 {
            y + if y >= 69 { 1900 } else { 2000 }
        } else {
            y
        }
    };
    Some(format!("{day:02}.{month:02}.{year:04}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpConfig;
    use std::sync::Mutex;

    struct FakeGet {
        requested: Mutex<Vec<String>>,
    }

    impl RawGet for FakeGet {
        fn get(&self, _client: &HttpClient, url: &str) -> Result<Vec<u8>> {
            self.requested.lock().unwrap().push(url.to_string());
            let host = url.split('/').nth(2).unwrap_or("example.com");
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><item><title>{host}</title><link>https://{host}/1</link></item></channel></rss>"#
            );
            Ok(xml.into_bytes())
        }
    }

    #[test]
    fn selects_language_feeds_go_parity() {
        let client = HttpClient::new(&HttpConfig::default());
        let raw = FakeGet { requested: Mutex::new(Vec::new()) };

        let en_items = fetch_news(&client, &raw, &sources("it", "en"), "it", "en", 1_790_344_800).unwrap();
        assert!(!en_items.is_empty());
        assert!(en_items.iter().all(|it| matches!(it.source.as_str(), "The Verge" | "Ars Technica" | "Hacker News")));

        raw.requested.lock().unwrap().clear();

        let uk_items = fetch_news(&client, &raw, &sources("it", "uk"), "it", "uk", 1_790_344_800).unwrap();
        assert!(!uk_items.is_empty());
        assert!(uk_items.iter().all(|it| matches!(it.source.as_str(), "Mezha.Media" | "ITC.ua" | "DOU")));
    }

    #[test]
    fn parses_rss_go_parity() {
        let sample_rss = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
  <channel>
    <title>Mezha.Media</title>
    <item>
      <title><![CDATA[Новий ШІ процесор від Intel]]></title>
      <link>https://mezha.media/news/intel-ai-chip/</link>
      <description><![CDATA[<p>Компанія Intel представила нову лінійку процесорів <strong>Lunar Lake</strong>.</p>]]></description>
      <pubDate>Fri, 25 Sep 2026 14:00:00 +0000</pubDate>
      <enclosure url="https://mezha.media/wp-content/uploads/intel.jpg" type="image/jpeg" />
    </item>
  </channel>
</rss>"#
            .as_bytes();

        // Two days after pubDate, so the date is shown in full.
        let articles = parse_feed(sample_rss, "Mezha.Media", "it", "uk", 1_790_517_600).unwrap();
        assert_eq!(articles.len(), 1);
        let art = &articles[0];
        assert_eq!(art.title, "Новий ШІ процесор від Intel");
        assert_eq!(art.source, "Mezha.Media");
        assert_eq!(art.image_url, "https://mezha.media/wp-content/uploads/intel.jpg");
        assert_eq!(art.description, "Компанія Intel представила нову лінійку процесорів Lunar Lake.");
        assert_eq!(art.pub_date, "25.09 14:00");
    }

    #[test]
    fn parses_atom_go_parity() {
        let sample_atom = br#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>OpenAI News</title>
  <entry>
    <title>OpenAI announces GPT-5 Preview</title>
    <link href="https://openai.com/news/gpt-5" rel="alternate"/>
    <summary>Today we are previewing our newest model.</summary>
    <updated>2026-09-25T12:00:00Z</updated>
  </entry>
</feed>"#;

        let articles = parse_feed(sample_atom, "OpenAI", "ai", "en", 1_790_344_800).unwrap();
        assert_eq!(articles.len(), 1);
        let art = &articles[0];
        assert_eq!(art.title, "OpenAI announces GPT-5 Preview");
        assert_eq!(art.link, "https://openai.com/news/gpt-5");
        assert_eq!(art.description, "Today we are previewing our newest model.");
    }
}
