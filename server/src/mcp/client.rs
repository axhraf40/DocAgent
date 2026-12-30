//! Client MCP (Model Context Protocol) par « Streamable HTTP » : des messages JSON-RPC envoyés en POST.
//! Le serveur répond en JSON ou par un flux SSE. Tout ce qu'il envoie est non fiable : adresse, taille et durée sont contrôlées.
use std::{net::{IpAddr, SocketAddr}, time::Duration};

use futures::StreamExt;
use reqwest::{Client, header::{ACCEPT, CONTENT_TYPE, HeaderName, HeaderValue}, redirect::Policy};
use serde_json::{Value, json};
use url::{Host, Url};

use super::images::{self, MAX_IMAGE, MAX_IMAGES};
use crate::text::clip;

/// Versions du protocole que ce client sait parler, la plus récente d'abord.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Résultat d'un outil : le texte, plus les images écrites en base64.
const MAX_CALL_BYTES: usize = MAX_BYTES + MAX_IMAGES * (MAX_IMAGE / 3 + 1) * 4;
const MAX_LINKS: usize = 10;
const MAX_TOOLS: usize = 100;
const MAX_PAGES: usize = 10;
pub const MAX_RESULT: usize = 20_000;
pub const DENIED: &str = "Le serveur refuse l'accès. Vérifiez la clé.";

#[derive(Debug)]
pub enum Refusal {
    /// adresse de cet ordinateur ou du réseau local, que l'administrateur peut autoriser
    Local,
    Other(String),
}

impl Refusal {
    pub fn message(&self) -> String {
        match self { Refusal::Local => "Les adresses de cet ordinateur ou du réseau local ne sont pas autorisées.".into(), Refusal::Other(text) => text.clone() }
    }
}

/// Adresse contrôlée. La connexion utilise exactement les adresses IP vérifiées, même si le nom change entre-temps.
#[derive(Debug)]
pub struct Address { pub url: Url, pub(super) ips: Vec<SocketAddr>, pub(super) local: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone { Public, Local, Forbidden }

fn zone(ip: IpAddr) -> Zone {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            if v4.is_loopback() || v4.is_private() { return Zone::Local; }
            // 169.254 (dont les métadonnées des hébergeurs), 100.64/10, tests, multidiffusion et plages réservées
            let reserved = a == 0 || v4.is_link_local() || (a == 100 && (64..128).contains(&b)) || (a, b, c) == (192, 0, 0) || (a, b, c) == (192, 88, 99)
                || v4.is_documentation() || (a == 198 && (18..20).contains(&b)) || a >= 224;
            if reserved { Zone::Forbidden } else { Zone::Public }
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() { return zone(IpAddr::V4(v4)); }
            let s = v6.segments();
            if s == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254] { return Zone::Forbidden; } // métadonnées d'Amazon
            if v6.is_loopback() || s[0] & 0xfe00 == 0xfc00 { return Zone::Local; }
            // Seul 2000::/3 est public, sauf les tunnels, qui peuvent cacher une adresse IPv4, et les exemples.
            let tunnel = (s[0] == 0x2001 && s[1] < 0x200) || s[0] == 0x2002 || (s[0] == 0x2001 && s[1] == 0xdb8) || (s[0] == 0x3fff && s[1] < 0x1000);
            if s[0] & 0xe000 == 0x2000 && !tunnel { Zone::Public } else { Zone::Forbidden }
        }
    }
}

pub async fn check(address: &str, allow_local: bool) -> Result<Address, Refusal> {
    let other = |text: &str| Refusal::Other(text.into());
    let address = address.trim();
    if address.is_empty() || address.len() > 2000 || address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(other("Indiquez l'adresse du serveur, par exemple https://exemple.fr/mcp."));
    }
    let mut url = Url::parse(address).map_err(|_| other("Cette adresse n'est pas valide."))?;
    if !matches!(url.scheme(), "https" | "http") { return Err(other("L'adresse doit commencer par https://.")); }
    if !url.username().is_empty() || url.password().is_some() { return Err(other("Mettez la clé dans le champ prévu, pas dans l'adresse.")); }
    url.set_fragment(None);
    let port = url.port_or_known_default().unwrap_or(443);
    let ips: Vec<SocketAddr> = match url.host() {
        None => return Err(other("Cette adresse n'a pas de nom de serveur.")),
        Some(Host::Ipv4(ip)) => vec![(ip, port).into()],
        Some(Host::Ipv6(ip)) => vec![(ip, port).into()],
        Some(Host::Domain(name)) => {
            let found = tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((name, port))).await;
            found.ok().and_then(|r| r.ok()).map(|r| r.collect()).unwrap_or_default()
        }
    };
    if ips.is_empty() { return Err(other("Le nom de ce serveur est introuvable. Vérifiez l'adresse et votre connexion.")); }
    let zones: Vec<Zone> = ips.iter().map(|a| zone(a.ip())).collect();
    if zones.contains(&Zone::Forbidden) { return Err(other("Cette adresse est réservée : le site ne s'y connecte pas.")); }
    let local = zones.contains(&Zone::Local);
    if local && !allow_local { return Err(Refusal::Local); }
    Ok(Address { url, ips, local })
}

/// Où se connecter, et la clé à présenter : (nom de l'en-tête, valeur).
#[derive(Clone)]
pub struct Target { pub url: String, pub auth: Option<(String, String)>, pub allow_local: bool }

pub struct Session {
    http: Client, url: Url, secret: Option<String>, timeout: Duration, last_id: u64,
    session: Option<HeaderValue>, version: Option<&'static str>,
    pub name: Option<String>, pub server_version: Option<String>,
}

type Reply<T> = Result<T, String>;

/// Ce qu'un outil a rendu. `text` est lu par le modèle ; les images et les liens sont pour la personne.
#[derive(Default)]
pub struct Output { pub text: String, pub failed: bool, pub data: Value, pub images: Vec<Vec<u8>>, pub links: Vec<Value> }

/// Lien à montrer, avec son nom de domaine. Le site ne l'ouvre jamais lui-même.
fn link(address: &str) -> Option<Value> {
    let url = Url::parse(address).ok().filter(|u| u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && address.len() <= 2000)?;
    Some(json!({"url": url.as_str(), "host": url.host_str()?}))
}

/// Ouvre une session. Les erreurs sont des phrases pour l'utilisateur, sans adresse ni clé.
pub async fn connect(target: &Target, timeout: Duration) -> Reply<Session> {
    let address = check(&target.url, target.allow_local).await.map_err(|e| e.message())?;
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some((name, value)) = &target.auth {
        if address.url.scheme() == "http" && !address.local { return Err("Cette adresse n'est pas chiffrée : la clé ne peut pas y être envoyée. Utilisez https://.".into()); }
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "Le nom de l'en-tête n'est pas valide.")?;
        let mut value = HeaderValue::from_str(value).map_err(|_| "La clé contient un caractère interdit.")?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    // Une redirection n'est suivie que sur le même serveur, donc sur l'adresse IP déjà vérifiée.
    let redirects = Policy::custom(|a| {
        let same = a.previous().first().is_some_and(|first| first.origin() == a.url().origin());
        if same && a.previous().len() <= 3 { a.follow() } else { a.stop() }
    });
    let mut http = Client::builder().no_proxy().redirect(redirects).default_headers(headers).connect_timeout(Duration::from_secs(10)).user_agent("DocAgent");
    if let Some(Host::Domain(name)) = address.url.host() { http = http.resolve_to_addrs(name, &address.ips); }
    let http = http.build().map_err(|_| "La connexion n'a pas pu être préparée.")?;
    let mut s = Session { http, url: address.url, secret: target.auth.as_ref().map(|a| a.1.clone()), timeout, last_id: 0, session: None, version: None, name: None, server_version: None };
    let hello = s.request("initialize", json!({"protocolVersion": VERSIONS[0], "capabilities": {}, "clientInfo": {"name": "DocAgent", "version": env!("CARGO_PKG_VERSION")}})).await?;
    let version = hello["protocolVersion"].as_str().unwrap_or("");
    s.version = Some(VERSIONS.into_iter().find(|v| *v == version).ok_or("Ce serveur utilise une version du protocole MCP que le site ne connaît pas.")?);
    let info = |key: &str, max| hello["serverInfo"][key].as_str().map(|v| clip(v, max)).filter(|v| !v.is_empty());
    (s.name, s.server_version) = (info("name", 200), info("version", 100));
    s.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), None).await?;
    Ok(s)
}

impl Session {
    /// Cache la clé si le serveur la renvoie dans une réponse.
    fn clean(&self, text: &str) -> String {
        let Some(secret) = &self.secret else { return text.into() };
        let bare = secret.rsplit(' ').next().unwrap_or(secret);
        if bare.len() < 6 { text.into() } else { text.replace(bare, "[clé cachée]") }
    }

    async fn request(&mut self, method: &str, params: Value) -> Reply<Value> {
        self.last_id += 1;
        let id = self.last_id;
        let mut answer = self.post(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), Some(id)).await?;
        if let Some(error) = answer.get("error") {
            let text = clip(&self.clean(error["message"].as_str().unwrap_or("")), 200);
            return Err(if text.is_empty() { "Le serveur a répondu par une erreur.".into() } else { format!("Le serveur a répondu par une erreur : {text}") });
        }
        Ok(answer["result"].take())
    }

    /// Envoie un message. Avec un numéro, attend la réponse qui le porte ; la durée limite couvre tout l'échange.
    async fn post(&mut self, message: Value, id: Option<u64>) -> Reply<Value> {
        let work = self.exchange(message, id);
        let (value, session) = tokio::time::timeout(self.timeout, work).await.map_err(|_| "Le serveur n'a pas répondu à temps.")??;
        if session.is_some() { self.session = session; }
        Ok(value)
    }

    async fn exchange(&self, message: Value, id: Option<u64>) -> Reply<(Value, Option<HeaderValue>)> {
        let limit = if message["method"] == "tools/call" { MAX_CALL_BYTES } else { MAX_BYTES };
        let mut r = self.http.post(self.url.clone()).header(CONTENT_TYPE, "application/json").header(ACCEPT, "application/json, text/event-stream").body(message.to_string());
        if let Some(session) = &self.session { r = r.header("mcp-session-id", session); }
        if let Some(version) = self.version { r = r.header("mcp-protocol-version", version); }
        let response = r.send().await.map_err(|_| "La connexion au serveur a échoué.")?;
        match response.status().as_u16() {
            200..=299 => {}
            401 => return Err(DENIED.into()),
            403 => return Err("Le serveur refuse l'accès avec cette clé ou ce compte.".into()),
            300..=399 => return Err("Le serveur renvoie vers une autre adresse. Pour votre sécurité, elle n'est pas suivie.".into()),
            404 | 405 => return Err("Aucun serveur MCP ne répond à cette adresse.".into()),
            429 => return Err("Le serveur reçoit trop de demandes. Réessayez plus tard.".into()),
            code => return Err(format!("Le serveur a répondu par une erreur {code}.")),
        }
        let session = response.headers().get("mcp-session-id").cloned();
        let Some(id) = id else { return Ok((Value::Null, session)) };
        let kind = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        let stream = kind.starts_with("text/event-stream");
        if !stream && !kind.starts_with("application/json") { return Err("Cette adresse ne répond pas comme un serveur MCP.".into()); }
        let (mut body, mut buffer, mut data, mut size) = (response.bytes_stream(), Vec::new(), String::new(), 0);
        while let Some(part) = body.next().await {
            let part = part.map_err(|_| "La réponse du serveur a été interrompue.")?;
            size += part.len();
            if size > limit { return Err("La réponse du serveur est trop longue.".into()); }
            let mut from = buffer.len(); // le début a déjà été lu : une image tient sur une seule très longue ligne
            buffer.extend_from_slice(&part);
            if !stream { continue; }
            // Un événement SSE : des lignes « data: », puis une ligne vide. Les autres messages du serveur sont ignorés.
            let mut start = 0;
            while let Some(end) = buffer[from..].iter().position(|b| *b == b'\n').map(|n| from + n) {
                let line = String::from_utf8_lossy(&buffer[start..end]).trim_end_matches('\r').to_string();
                (start, from) = (end + 1, end + 1);
                if let Some(text) = line.strip_prefix("data:") { data.push_str(text.strip_prefix(' ').unwrap_or(text)); data.push('\n'); }
                if line.is_empty() && let Some(found) = answer(data.as_bytes(), id) { return Ok((found, session)); }
                if line.is_empty() { data.clear(); }
            }
            buffer.drain(..start);
        }
        if stream { buffer = [data.as_bytes(), buffer.strip_prefix(b"data:").unwrap_or(&buffer)].concat(); }
        answer(&buffer, id).map(|found| (found, session)).ok_or_else(|| "Le serveur a répondu sans donner de résultat.".into())
    }

    /// Outils proposés en ce moment, tels que le serveur les décrit.
    pub async fn tools(&mut self) -> Reply<Vec<Value>> {
        let (mut out, mut cursor) = (Vec::new(), None::<String>);
        for _ in 0..MAX_PAGES {
            let mut page = self.request("tools/list", cursor.map_or_else(|| json!({}), |c| json!({"cursor": c}))).await?;
            match page["tools"].take() { Value::Array(tools) => out.extend(tools), _ => return Err("Le serveur n'a pas donné la liste de ses outils.".into()) }
            cursor = page["nextCursor"].as_str().filter(|c| !c.is_empty()).map(String::from);
            if cursor.is_none() || out.len() >= MAX_TOOLS { break; }
        }
        out.truncate(MAX_TOOLS);
        Ok(out)
    }

    /// Appelle l'outil et trie ce qu'il rend. Le modèle apprend qu'une image existe, sans en recevoir les octets.
    pub async fn call(&mut self, tool: &str, args: &Value) -> Reply<Output> {
        let result = self.request("tools/call", json!({"name": tool, "arguments": args})).await?;
        let mut out = Output { failed: result["isError"] == true, ..Default::default() };
        let mut parts: Vec<String> = Vec::new();
        for c in result["content"].as_array().into_iter().flatten() {
            let text = match c["type"].as_str().unwrap_or("") {
                "text" => c["text"].as_str().map(String::from),
                "resource" => c["resource"]["text"].as_str().map(String::from),
                "resource_link" => c["uri"].as_str().map(|u| {
                    if self.clean(u) == u && out.links.len() < MAX_LINKS { out.links.extend(link(u)); }
                    format!("[lien : {u}]")
                }),
                "image" if out.images.len() >= MAX_IMAGES => Some(format!("[image non affichée : {MAX_IMAGES} images au plus]")),
                "image" => Some(match images::decode(c) {
                    Ok(image) => { out.images.push(image); "[image rendue par l'outil, montrée à la personne]".into() }
                    Err(why) => format!("[image non affichée : {why}]"),
                }),
                other => Some(format!("[contenu « {} » non affiché]", clip(other, 30))),
            };
            parts.extend(text);
        }
        if parts.iter().map(String::len).sum::<usize>() > MAX_BYTES { return Err("La réponse du serveur est trop longue.".into()); }
        let structured = &result["structuredContent"];
        out.data = if structured.is_object() { serde_json::from_str(&self.clean(&structured.to_string())).unwrap_or_default() } else { parts.iter().filter_map(|p| serde_json::from_str(&self.clean(p)).ok()).find(Value::is_object).unwrap_or_default() };
        if parts.is_empty() && !structured.is_null() { parts.push(structured.to_string()); }
        let text = self.clean(parts.join("\n").trim());
        out.text = if text.chars().count() > MAX_RESULT { text.chars().take(MAX_RESULT).collect::<String>() + "\n[résultat coupé]" } else { text };
        Ok(out)
    }

    /// Prévient le serveur que la session est finie. Un échec est sans conséquence.
    pub async fn close(self) {
        let Some(session) = self.session else { return };
        let mut r = self.http.delete(self.url).header("mcp-session-id", session).timeout(Duration::from_secs(2));
        if let Some(version) = self.version { r = r.header("mcp-protocol-version", version); }
        tokio::spawn(async move { let _ = r.send().await; });
    }
}

/// La réponse au message `id`, seule ou dans une liste.
fn answer(text: &[u8], id: u64) -> Option<Value> {
    let value: Value = serde_json::from_slice(text).ok()?;
    let all = match value { Value::Array(list) => list, one => vec![one] };
    all.into_iter().find(|m| m["id"] == id && (m.get("result").is_some() || m.get("error").is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_sorted_by_zone() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "::1", "fd12::1", "::ffff:127.0.0.1"] { assert_eq!(zone(ip.parse().unwrap()), Zone::Local, "{ip}"); }
        for ip in ["169.254.169.254", "0.0.0.0", "100.100.100.200", "224.0.0.1", "255.255.255.255", "198.18.0.1", "::", "fe80::1", "fd00:ec2::254", "64:ff9b::7f00:1",
                   "2002:7f00:1::", "2001:0:1::", "::ffff:169.254.169.254", "::127.0.0.1"] { assert_eq!(zone(ip.parse().unwrap()), Zone::Forbidden, "{ip}"); }
        for ip in ["8.8.8.8", "172.32.0.1", "2606:4700::1111", "2001:4860:4860::8888"] { assert_eq!(zone(ip.parse().unwrap()), Zone::Public, "{ip}"); }
    }

    #[tokio::test]
    async fn bad_addresses_are_refused() {
        for url in ["", "ftp://exemple.fr", "file:///etc/passwd", "https://", "https://u:p@exemple.fr", "https://ex emple.fr", "http://169.254.169.254/latest"] {
            assert!(matches!(check(url, true).await, Err(Refusal::Other(_))), "{url}");
        }
        for url in ["http://127.0.0.1:8601", "http://localhost/mcp", "http://2130706433/", "http://0x7f.1/", "http://[::1]/", "http://[::ffff:10.0.0.1]/"] {
            assert!(matches!(check(url, false).await, Err(Refusal::Local)), "{url}");
            assert!(check(url, true).await.is_ok(), "{url}");
        }
    }
}
