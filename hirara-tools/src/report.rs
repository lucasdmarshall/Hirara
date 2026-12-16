//! Branded HTML from sections, tables and chart specs. Raster charts and PDF
//! are produced by the existing chart_render and html_to_pdf tools.
use serde_json::{Value, json};

pub fn run(v: &Value) -> Result<Value, String> {
    let title = v.get("title").and_then(Value::as_str).unwrap_or("Report");
    let brand = v.get("brand").and_then(Value::as_str).unwrap_or("Hirara");
    let sections = v
        .get("sections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body><header>{}</header>",
        escape(title),
        escape(brand)
    );
    let mut callouts = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let heading = section
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Section");
        html.push_str(&format!(
            "<section id=\"s{i}\"><h2>{}</h2>",
            escape(heading)
        ));
        if let Some(body) = section.get("body").and_then(Value::as_str) {
            html.push_str(&format!("<p>{}</p>", escape(body)));
        }
        if let Some(table) = section.get("table") {
            html.push_str(&table_html(table));
        }
        if let Some(chart) = section.get("chart") {
            html.push_str(&format!("<figure id=\"chart-{i}\">Chart</figure>"));
            callouts.push(json!({"tool": "chart_render", "section": i, "spec": chart}));
        }
        html.push_str("</section>");
    }
    html.push_str("</body></html>");
    let format = v.get("format").and_then(Value::as_str).unwrap_or("html");
    if format == "pdf" {
        callouts.push(json!({"tool": "html_to_pdf", "html": html}));
    }
    Ok(json!({"title": title, "format": format, "html": html, "callouts": callouts, "error": null}))
}

fn table_html(table: &Value) -> String {
    let headers = table.get("headers").and_then(Value::as_array);
    let rows = table.get("rows").and_then(Value::as_array);
    let mut html = String::from("<table><thead><tr>");
    for header in headers.into_iter().flatten() {
        html.push_str(&format!(
            "<th>{}</th>",
            escape(header.as_str().unwrap_or(""))
        ));
    }
    html.push_str("</tr></thead><tbody>");
    for row in rows.into_iter().flatten() {
        html.push_str("<tr>");
        for cell in row.as_array().into_iter().flatten() {
            let text = match cell {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            html.push_str(&format!("<td>{}</td>", escape(&text)));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    html
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_table_and_names_the_chart_call() {
        let v = run(&json!({
            "title": "Weekly",
            "brand": "Northwind",
            "sections": [{
                "title": "Spend",
                "table": {"headers": ["Vendor", "Total"], "rows": [["Acme", 10]]},
                "chart": {"type": "bar", "series": [10]}
            }],
            "format": "pdf"
        }))
        .unwrap();
        assert!(v["html"].as_str().unwrap().contains("Northwind"));
        assert!(v["html"].as_str().unwrap().contains("<td>Acme</td>"));
        assert!(
            v["callouts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["tool"] == "chart_render")
        );
        assert!(
            v["callouts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["tool"] == "html_to_pdf")
        );
    }
}
