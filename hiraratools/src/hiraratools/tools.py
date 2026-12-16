"""Thin call into the Rust scenario tools."""

from __future__ import annotations

import json

TOOL_NAMES = (
    "source_ingest",
    "monitor_job",
    "notify_send",
    "record_match",
    "snapshot_store",
    "report_render",
    "language_normalize",
    "text_diff",
    "invoice_intake",
    "invoice_match_po",
    "invoice_post_accounting",
    "support_ingest",
    "support_triage",
    "support_reply_send",
    "email_auth_check",
    "tls_inspect",
    "security_audit",
    "recording_transcribe",
    "call_qa_score",
    "action_tracker",
    "resume_intake",
    "resume_shortlist",
    "interview_schedule",
    "contract_review",
    "contract_sign_request",
    "competitor_snapshot",
    "competitor_diff_report",
    "report_build",
    "report_deliver",
    "incident_diagnose",
    "incident_remediate",
    "incident_alert",
    "stock_scan",
    "receipt_digitize",
    "reorder_check",
)

_DESCRIPTIONS = {
    "source_ingest": "Dedupe a folder, zip or mbox and route each file to pdf_read, ocr_read, office_read or email_read.",
    "monitor_job": "Run a named tool on a cron or interval and keep the run history.",
    "notify_send": "Preview an outbound email, chat or file drop, then send it. Irreversible.",
    "record_match": "Fuzzy-match two record sets and return matches, mismatches and unmatched rows.",
    "snapshot_store": "Store a versioned JSON snapshot and diff two versions.",
    "report_render": "Assemble branded HTML from sections, tables and chart specs.",
    "language_normalize": "Detect English, Unicode Burmese and Zawgyi, and convert Zawgyi to Unicode.",
    "text_diff": "Diff two texts by clause, sentence or word, including moves.",
    "invoice_intake": "Parse invoice text, score confidence, and dedupe by hash or supplier, number and total.",
    "invoice_match_po": "Match invoices to purchase orders and flag total and bank-detail differences.",
    "invoice_post_accounting": "Draft ledger entries, then post them after the preview token matches. Irreversible.",
    "support_ingest": "Normalize support messages, including Zawgyi to Unicode, and keep the thread id.",
    "support_triage": "Categorize a message, cite a knowledge-base passage, and draft a template reply.",
    "support_reply_send": "Preview approved drafts, then send them. Irreversible.",
    "email_auth_check": "Grade SPF, DKIM, DMARC, MTA-STS and TLS-RPT from records or live DNS.",
    "tls_inspect": "Read a certificate and report expiry, names and a grade.",
    "security_audit": "Combine mail and TLS findings into a scored memo. Requires a signed scope. Egress.",
    "recording_transcribe": "Attach segments and quality notes to a transcript from the existing transcribe tool.",
    "call_qa_score": "Score a call against a rubric with quoted evidence and list action items.",
    "action_tracker": "Store action items and list open, done and overdue ones.",
    "resume_intake": "Anonymize a resume and seal name, photo, age and gender.",
    "resume_shortlist": "Rank profiles from a rubric with cited evidence. Parse failures go to review.",
    "interview_schedule": "Propose interview slots, then book them after the preview token matches.",
    "contract_review": "Redline two contract versions, flag playbook risks, and render a memo.",
    "contract_sign_request": "Draft an e-sign envelope, then send it after the preview token matches.",
    "competitor_snapshot": "Store prices, features and news for a competitor.",
    "competitor_diff_report": "Diff stored competitor snapshots and render the changes.",
    "report_build": "Compute KPI deltas from read-only query results and render the report.",
    "report_deliver": "Preview a report delivery, then send it. Irreversible.",
    "incident_diagnose": "Build a timeline and rank runbooks against the events.",
    "incident_remediate": "Run one allowlisted runbook step. Free-form commands are refused.",
    "incident_alert": "Preview an incident alert, then send it. Irreversible.",
    "stock_scan": "Match scanned codes to SKUs and draft a stock movement.",
    "receipt_digitize": "Turn receipt text into lines and match them to the SKU map.",
    "reorder_check": "List low stock, suggest quantities, and draft purchase orders.",
}


def tool_schemas() -> list[dict]:
    return [
        {
            "name": name,
            "description": _DESCRIPTIONS[name],
            "input_schema": {"type": "object", "additionalProperties": True},
        }
        for name in TOOL_NAMES
    ]


def call_tool(name: str, arguments: dict | None) -> dict:
    if name not in TOOL_NAMES:
        return {"error": f"unknown tool: {name}"}
    try:
        from hirara_tools import run
    except ImportError:
        return {"error": "hirara-tools is not installed"}
    payload = {"action": name, **(arguments or {})}
    return json.loads(run(json.dumps(payload)))


__all__ = ["TOOL_NAMES", "call_tool", "tool_schemas"]
