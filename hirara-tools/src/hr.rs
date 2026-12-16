//! Resume intake, shortlist, and interview proposals.
//! Name, photo, age, and gender are sealed and never used to rank.
use crate::notify;
use crate::util::sha256_hex;
use hirara_policy::engine::batch_digest;
use serde_json::{Value, json};

pub fn intake(v: &Value) -> Result<Value, String> {
    let resumes = v
        .get("resumes")
        .and_then(Value::as_array)
        .ok_or("resumes must be a list")?;
    let mut profiles = Vec::new();
    let mut sealed = Vec::new();
    for resume in resumes {
        let id = resume
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("resume")
            .to_string();
        let text = resume.get("text").and_then(Value::as_str).unwrap_or("");
        if text.trim().is_empty() {
            profiles.push(json!({"id": id, "status": "review", "reason": "no text; needs office_read or pdf_read"}));
            continue;
        }
        let name = line_value(text, "Name");
        let age = line_value(text, "Age");
        let gender = line_value(text, "Gender");
        let photo = line_value(text, "Photo");
        let mut skills = line_value(text, "Skills")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if skills.is_empty() {
            skills = crate::extract::skill_hits(text);
        }
        let secrets = [name.as_str(), age.as_str(), gender.as_str(), photo.as_str()];
        let evidence = text
            .lines()
            .filter_map(|line| {
                let rest = line.trim().strip_prefix("Page ")?;
                let (page, quote) = rest.split_once(':')?;
                let mut quote = quote.trim().to_string();
                for secret in secrets {
                    if secret.chars().count() >= 2 {
                        quote = quote.replace(secret, "[redacted]");
                    }
                }
                Some(json!({"page": page.trim(), "quote": quote}))
            })
            .collect::<Vec<_>>();
        let seal_id = sha256_hex(format!("{id}|{name}|{age}|{gender}|{photo}").as_bytes());
        sealed.push(json!({"seal_id": seal_id, "profile_id": id, "name": name, "age": age, "gender": gender, "photo": !photo.is_empty()}));
        profiles.push(json!({
            "id": id,
            "skills": skills,
            "evidence": evidence,
            "seal_id": seal_id,
            "status": "parsed",
        }));
    }
    Ok(
        json!({"profiles": profiles, "sealed": sealed, "callouts": [{"tool": "office_read"}, {"tool": "pdf_read"}], "error": null}),
    )
}

pub fn shortlist(v: &Value) -> Result<Value, String> {
    let profiles = v
        .get("profiles")
        .and_then(Value::as_array)
        .ok_or("profiles must be a list")?;
    let must: Vec<String> = v
        .pointer("/rubric/must_haves")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(|s| s.to_lowercase()))
                .collect()
        })
        .unwrap_or_default();
    let weights = v.pointer("/rubric/weights").cloned().unwrap_or(json!({}));
    let mut ranked = Vec::new();
    let mut borderline = Vec::new();
    let mut review = Vec::new();
    for profile in profiles {
        if profile.get("status").and_then(Value::as_str) == Some("review")
            || profile.get("skills").is_none()
        {
            review.push(json!({"id": profile.get("id"), "reason": "parse failure goes to review, not a rejection"}));
            continue;
        }
        let skills: Vec<String> = profile
            .get("skills")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|s| s.as_str().map(|s| s.to_lowercase()))
                    .collect()
            })
            .unwrap_or_default();
        let missing: Vec<&str> = must
            .iter()
            .filter(|need| !skills.iter().any(|s| s == *need))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() {
            review.push(
                json!({"id": profile.get("id"), "reason": "missing must-have", "missing": missing}),
            );
            continue;
        }
        let evidence = profile
            .get("evidence")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut earned = 0.0;
        let mut possible = 0.0;
        let mut cited = Vec::new();
        for skill in &skills {
            let weight = weights.get(skill).and_then(Value::as_f64).unwrap_or(1.0);
            possible += weight;
            let quote = evidence.iter().find(|item| {
                item.get("quote")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(skill)
            });
            earned += if quote.is_some() {
                weight
            } else {
                weight * 0.5
            };
            cited.push(json!({"skill": skill, "weight": weight, "quote": quote.map(|q| q.get("quote").cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null), "page": quote.and_then(|q| q.get("page").cloned())}));
        }
        let score = if possible == 0.0 {
            0.0
        } else {
            (earned / possible * 100.0).round()
        };
        let row = json!({"id": profile.get("id"), "score": score, "evidence": cited});
        if score >= 75.0 {
            ranked.push(row);
        } else {
            borderline.push(row);
        }
    }
    ranked.sort_by(|a, b| {
        b["score"]
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&a["score"].as_f64().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(json!({
        "ranked": ranked,
        "borderline": borderline,
        "review": review,
        "fairness": {"used_sealed_fields": false, "note": "ranking uses skills and cited evidence only; name, photo, age and gender stay sealed"},
        "error": null,
    }))
}

pub fn schedule(v: &Value) -> Result<Value, String> {
    let people = v
        .get("shortlist")
        .and_then(Value::as_array)
        .ok_or("shortlist must be a list")?;
    let duration = v.get("duration_min").and_then(Value::as_i64).unwrap_or(45);
    let start = v
        .pointer("/window/start")
        .and_then(Value::as_str)
        .unwrap_or("2026-04-06T09:00:00Z");
    let end = v
        .pointer("/window/end")
        .and_then(Value::as_str)
        .unwrap_or("2026-04-06T17:00:00Z");
    let busy = v
        .get("busy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let timezone = v.get("timezone").and_then(Value::as_str).unwrap_or("UTC");
    let mut slots = Vec::new();
    let mut cursor = parse_when(start)?;
    let limit = parse_when(end)?;
    let step = time::Duration::minutes(duration);
    while cursor.checked_add(step).is_some_and(|end| end <= limit) && slots.len() < 3 {
        let slot_end = cursor.checked_add(step).ok_or("slot overflow")?;
        let blocked = busy.iter().any(|item| overlaps(cursor, slot_end, item));
        if !blocked {
            slots.push(json!({"start": stamp(cursor)?, "end": stamp(slot_end)?, "panel": v.get("panel").cloned().unwrap_or(json!([])), "timezone": timezone}));
        }
        cursor = slot_end;
    }
    let invites: Vec<Value> = people
        .iter()
        .map(|person| {
            let who = person.as_str().unwrap_or("candidate");
            notify::run(&json!({
                "to": format!("{who}@shortlist.invalid"),
                "subject": "Interview",
                "body": format!("{duration} minutes, timezone {timezone}"),
            }))
            .unwrap_or(json!({}))
        })
        .collect();
    let call_values: Vec<Value> = slots
        .iter()
        .map(|slot| json!({"shortlist": people, "slot": slot, "timezone": timezone}))
        .collect();
    let refs: Vec<(&str, &Value)> = call_values
        .iter()
        .map(|value| ("interview_schedule", value))
        .collect();
    let digest = batch_digest(&refs);
    let decision = match crate::approval::preview_or_commit(&digest, v) {
        Ok(held) => held,
        Err(reason) => {
            return Ok(json!({
                "status": "proposed",
                "slots": slots,
                "invites": invites,
                "preview_token": crate::approval::issue(&digest, crate::approval::ttl_of(v)),
                "error": format!("preview token was {reason}"),
            }));
        }
    };
    if let Some(token) = decision {
        return Ok(json!({
            "status": "proposed",
            "slots": slots,
            "invites": invites,
            "preview_token": token,
            "error": null,
        }));
    }
    Ok(json!({
        "status": "booked",
        "slots": slots,
        "batch_hash": digest,
        "connector_call": {"tool": "connector_call", "args": {"action": "book", "slots": slots}},
        "reminder": {"tool": "monitor_job", "interval_secs": 86400, "name": "interview-reminder"},
        "error": null,
    }))
}

fn line_value(text: &str, label: &str) -> String {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(&format!("{label}:")))
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

fn parse_when(text: &str) -> Result<time::OffsetDateTime, String> {
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())
}

fn stamp(t: time::OffsetDateTime) -> Result<String, String> {
    t.format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| e.to_string())
}

fn overlaps(start: time::OffsetDateTime, end: time::OffsetDateTime, busy: &Value) -> bool {
    let Ok(busy_start) = parse_when(busy.get("start").and_then(Value::as_str).unwrap_or("")) else {
        return false;
    };
    let Ok(busy_end) = parse_when(busy.get("end").and_then(Value::as_str).unwrap_or("")) else {
        return false;
    };
    start < busy_end && end > busy_start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_identity_and_does_not_reject() {
        let intake = intake(&json!({"resumes": [
            {"id": "r1", "text": "Name: Ada Lovelace\nAge: 36\nGender: female\nPhoto: face.jpg\nSkills: rust, sql\nPage 1: Built a rust compiler"},
            {"id": "r2", "text": ""}
        ]})).unwrap();
        assert!(intake["sealed"][0]["name"] == "Ada Lovelace");
        assert!(intake["profiles"][0].get("name").is_none());
        let listed = shortlist(&json!({
            "profiles": intake["profiles"],
            "rubric": {"must_haves": ["rust"], "weights": {"rust": 2, "sql": 1}}
        }))
        .unwrap();
        assert_eq!(listed["ranked"][0]["id"], "r1");
        assert_eq!(listed["ranked"][0]["evidence"][0]["page"], "1");
        assert_eq!(listed["review"][0]["id"], "r2");
        assert_eq!(listed["fairness"]["used_sealed_fields"], false);
        assert!(!listed.to_string().contains("\"status\":\"reject\""));
        let proposed = schedule(&json!({
            "shortlist": ["r1"],
            "duration_min": 45,
            "window": {"start": "2026-04-06T09:00:00Z", "end": "2026-04-06T12:00:00Z"},
            "busy": [{"start": "2026-04-06T09:00:00Z", "end": "2026-04-06T09:45:00Z"}],
            "timezone": "UTC"
        }))
        .unwrap();
        assert_eq!(proposed["status"], "proposed");
        assert_ne!(proposed["slots"][0]["start"], "2026-04-06T09:00:00+00:00");
    }
}
