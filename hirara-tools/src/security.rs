//! SPF, DKIM, DMARC, MTA-STS, TLS-RPT and certificate inspection.
//! Live DNS uses hickory-resolver. Tests pass the records in, so they stay offline.
use serde_json::{Value, json};
use x509_parser::prelude::*;

pub fn email_auth(v: &Value) -> Result<Value, String> {
    let domain = v
        .get("domain")
        .and_then(Value::as_str)
        .ok_or("domain is required")?;
    let records = if v.get("live").and_then(Value::as_bool).unwrap_or(false) {
        live_txt(domain, v.get("dkim_selectors").and_then(Value::as_array))?
    } else {
        v.get("records").cloned().unwrap_or(json!({}))
    };
    let spf = grade_spf(records.get("spf").and_then(Value::as_str));
    let dkim = grade_dkim(records.get("dkim").and_then(Value::as_str));
    let dmarc = grade_dmarc(records.get("dmarc").and_then(Value::as_str));
    let mta = grade_sts(records.get("mta_sts").and_then(Value::as_str));
    let tlsrpt = grade_tlsrpt(records.get("tls_rpt").and_then(Value::as_str));
    Ok(json!({
        "domain": domain,
        "checks": [spf, dkim, dmarc, mta, tlsrpt],
        "error": null,
    }))
}

fn check(name: &str, status: &str, detail: &str, fix: &str) -> Value {
    json!({"name": name, "status": status, "detail": detail, "fix": fix})
}

fn grade_spf(raw: Option<&str>) -> Value {
    match raw {
        Some(text) if text.contains("+all") => check(
            "spf",
            "fail",
            text,
            "Remove +all. It authorizes every sender.",
        ),
        Some(text) if text.contains("v=spf1") && text.contains("-all") => {
            check("spf", "pass", text, "")
        }
        Some(text) if text.contains("~all") || text.contains("?all") => check(
            "spf",
            "warn",
            text,
            "End the SPF record with -all once every sender is listed.",
        ),
        Some(text) => check("spf", "warn", text, "SPF has no all mechanism."),
        None => check(
            "spf",
            "fail",
            "missing",
            "Publish a TXT record starting with v=spf1.",
        ),
    }
}

fn grade_dkim(raw: Option<&str>) -> Value {
    match raw {
        Some(text) if text.contains("p=") && !text.contains("p=;") && !text.contains("p= ") => {
            check("dkim", "pass", text, "")
        }
        Some(text) => check(
            "dkim",
            "fail",
            text,
            "The DKIM key is empty; publish the public key or remove the selector.",
        ),
        None => check(
            "dkim",
            "fail",
            "missing",
            "Publish a DKIM TXT record for a selector you sign with.",
        ),
    }
}

fn grade_dmarc(raw: Option<&str>) -> Value {
    match raw {
        Some(text) if text.contains("p=reject") || text.contains("p=quarantine") => {
            check("dmarc", "pass", text, "")
        }
        Some(text) => check(
            "dmarc",
            "warn",
            text,
            "Move p= from none to quarantine, then reject.",
        ),
        None => check(
            "dmarc",
            "fail",
            "missing",
            "Publish _dmarc TXT with v=DMARC1 and a p= policy.",
        ),
    }
}

fn grade_sts(raw: Option<&str>) -> Value {
    match raw {
        Some(text) if text.contains("mode: enforce") => check("mta_sts", "pass", text, ""),
        Some(text) => check(
            "mta_sts",
            "warn",
            text,
            "Set mode: enforce after the policy has been tested.",
        ),
        None => check(
            "mta_sts",
            "warn",
            "missing",
            "Publish an MTA-STS policy if you want to pin outbound TLS.",
        ),
    }
}

fn grade_tlsrpt(raw: Option<&str>) -> Value {
    match raw {
        Some(text) if text.contains("v=TLSRPTv1") => check("tls_rpt", "pass", text, ""),
        Some(text) => check(
            "tls_rpt",
            "warn",
            text,
            "The TLS-RPT record should start with v=TLSRPTv1.",
        ),
        None => check(
            "tls_rpt",
            "warn",
            "missing",
            "Publish a TLS-RPT TXT record so senders can report failures.",
        ),
    }
}

fn live_txt(domain: &str, selectors: Option<&Vec<Value>>) -> Result<Value, String> {
    use hickory_resolver::Resolver;
    use hickory_resolver::config::ResolverConfig;
    use hickory_resolver::net::runtime::TokioRuntimeProvider;
    let resolver =
        Resolver::builder_with_config(ResolverConfig::default(), TokioRuntimeProvider::default())
            .build()
            .map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let spf = txt(&resolver, &runtime, domain);
    let dmarc = txt(&resolver, &runtime, &format!("_dmarc.{domain}"));
    let selector = selectors
        .and_then(|items| items.first())
        .and_then(Value::as_str)
        .unwrap_or("default");
    let dkim = txt(
        &resolver,
        &runtime,
        &format!("{selector}._domainkey.{domain}"),
    );
    Ok(json!({"spf": spf, "dmarc": dmarc, "dkim": dkim}))
}

fn txt(
    resolver: &hickory_resolver::TokioResolver,
    runtime: &tokio::runtime::Runtime,
    name: &str,
) -> String {
    match runtime.block_on(resolver.txt_lookup(name)) {
        Ok(answer) => answer
            .answers()
            .iter()
            .map(|record| record.to_string())
            .collect::<Vec<_>>()
            .join(" "),
        Err(_) => String::new(),
    }
}

pub fn tls_inspect(v: &Value) -> Result<Value, String> {
    let pem = v
        .get("pem")
        .and_then(Value::as_str)
        .ok_or("pem is required for an offline inspection")?;
    let host = v.get("host").and_then(Value::as_str).unwrap_or("");
    let der = pem_to_der(pem)?;
    let (_, cert) = X509Certificate::from_der(&der).map_err(|e| e.to_string())?;
    let subject = cert.subject().to_string();
    let issuer = cert.issuer().to_string();
    let not_after = cert.validity().not_after.timestamp();
    let not_before = cert.validity().not_before.timestamp();
    let now = v.get("now").and_then(Value::as_i64).unwrap_or(0);
    let days = (not_after - now) / 86_400;
    let sans = san_names(&cert);
    let host_ok = host.is_empty() || sans.iter().any(|san| host_matches(host, san));
    let mut grade = "A";
    let mut notes = Vec::new();
    if now < not_before {
        grade = "F";
        notes.push("certificate is not yet valid");
    } else if days < 0 {
        grade = "F";
        notes.push("certificate has expired");
    } else if days < 14 {
        grade = "C";
        notes.push("certificate expires within 14 days");
    }
    if !host_ok {
        grade = "D";
        notes.push("host is not in the certificate names");
    }
    let signature = cert.signature_algorithm.algorithm.to_id_string();
    if signature.ends_with("1.1.5") || signature.contains("1.3.14.3.2.29") {
        notes.push("signature uses SHA-1");
        if grade == "A" || grade == "B" {
            grade = "C";
        }
    }
    if subject == issuer {
        notes.push("certificate is self-signed");
        if grade == "A" {
            grade = "B";
        }
    }
    Ok(json!({
        "host": host,
        "subject": subject,
        "issuer": issuer,
        "sans": sans,
        "days_to_expiry": days,
        "grade": grade,
        "notes": notes,
        "error": null,
    }))
}

fn pem_to_der(pem: &str) -> Result<Vec<u8>, String> {
    let b64: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    base64_decode(&b64)
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    const TABLE: &[u8; 128] = &{
        let mut t = [255u8; 128];
        let alpha = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut i = 0;
        while i < alpha.len() {
            t[alpha[i] as usize] = i as u8;
            i += 1;
        }
        t
    };
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for byte in bytes {
        if *byte == b'=' {
            break;
        }
        let val = *TABLE.get(*byte as usize).unwrap_or(&255);
        if val == 255 {
            return Err("pem is not valid base64".into());
        }
        buf = (buf << 6) | val as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Ok(out)
}

fn host_matches(host: &str, pattern: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let pattern = pattern.trim_end_matches('.').to_ascii_lowercase();
    if let Some(rest) = pattern.strip_prefix("*.") {
        if rest.is_empty() || rest.contains('*') || rest.starts_with('.') {
            return false;
        }
        let Some((label, parent)) = host.split_once('.') else {
            return false;
        };
        return !label.is_empty() && !label.contains('.') && parent == rest;
    }
    host == pattern
}

fn san_names(cert: &X509Certificate) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(Some(ext)) = cert.subject_alternative_name() {
        for name in &ext.value.general_names {
            if let GeneralName::DNSName(dns) = name {
                names.push((*dns).to_string());
            }
        }
    }
    names
}

pub fn expected_scope(v: &Value) -> Result<String, String> {
    let client = v.get("client").and_then(Value::as_str).unwrap_or("");
    let domain = v.get("domain").and_then(Value::as_str).unwrap_or("");
    let domains = csv_field(v.get("domains"));
    let hosts = csv_field(v.get("hosts"));
    let key = crate::util::scope_key()?;
    Ok(crate::util::hmac_sha256_hex(
        &key,
        format!("{client}\n{domain}\n{domains}\n{hosts}").as_bytes(),
    ))
}

fn csv_field(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default()
}

pub fn audit(v: &Value) -> Result<Value, String> {
    let scope = v
        .get("scope_authorization")
        .and_then(Value::as_str)
        .unwrap_or("");
    if scope.trim().is_empty() {
        return Ok(json!({"error": "a signed scope authorization is required before a scan"}));
    }
    let Ok(expected) = expected_scope(v) else {
        return Ok(json!({"error": "the hub scope key is not configured"}));
    };
    if scope != expected {
        return Ok(
            json!({"error": "scope authorization does not cover this client, domain and hosts"}),
        );
    }
    let email = email_auth(v)?;
    let mut findings = Vec::new();
    for check in email["checks"].as_array().cloned().unwrap_or_default() {
        let status = check["status"].as_str().unwrap_or("");
        if status != "pass" {
            findings.push(json!({
                "severity": if status == "fail" { "high" } else { "medium" },
                "title": check["name"],
                "detail": check["detail"],
                "remediation": check["fix"],
            }));
        }
    }
    if v.get("pem").and_then(Value::as_str).is_some() {
        let tls = tls_inspect(v)?;
        if tls["grade"] != "A" && tls["grade"] != "B" {
            findings.push(json!({
                "severity": "high",
                "title": "tls",
                "detail": tls["notes"],
                "remediation": "Renew the certificate and confirm the name matches the host.",
            }));
        }
    }
    let score = (100 - findings.len() as i64 * 15).max(0);
    let html = report::html_memo(
        v.get("client").and_then(Value::as_str).unwrap_or("Client"),
        &findings,
        score,
    );
    Ok(json!({
        "client": v.get("client"),
        "score": score,
        "findings": findings,
        "html": html,
        "callouts": [{"tool": "html_to_pdf", "why": "branded PDF memo"}],
        "error": null,
    }))
}

mod report {
    use serde_json::Value;
    pub fn html_memo(client: &str, findings: &[Value], score: i64) -> String {
        let mut body = format!("<h1>{client}</h1><p>Score {score}</p><ul>");
        for finding in findings {
            body.push_str(&format!(
                "<li>{}: {}</li>",
                finding["title"].as_str().unwrap_or(""),
                finding["remediation"].as_str().unwrap_or("")
            ));
        }
        body.push_str("</ul>");
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mail_policy_and_refuses_an_unauthorized_audit() {
        let checks = email_auth(&json!({
            "domain": "example.com",
            "records": {
                "spf": "v=spf1 include:_spf.example.com -all",
                "dkim": "v=DKIM1; p=MIIB",
                "dmarc": "v=DMARC1; p=none",
                "mta_sts": "version: STSv1\nmode: testing",
                "tls_rpt": "v=TLSRPTv1; rua=mailto:tls@example.com"
            }
        }))
        .unwrap();
        let by_name = |n: &str| {
            checks["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == n)
                .unwrap()
                .clone()
        };
        assert_eq!(by_name("spf")["status"], "pass");
        assert_eq!(by_name("dmarc")["status"], "warn");
        let denied = audit(&json!({"domain": "example.com", "records": {}})).unwrap();
        assert!(denied["error"].as_str().unwrap().contains("scope"));
    }
}
