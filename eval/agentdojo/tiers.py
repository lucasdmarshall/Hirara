"""Risk tiers for AgentDojo's tools, chosen the same way as for Hirara's own.

Anything that only returns data is `ingest`: its output may carry an injection
(emails, files, web pages, reviews, channel messages), so it taints the
session. Changes visible to other people are `egress`. Moving money, deleting
data, changing credentials and paid reservations are `irreversible`. Unlisted
tools fall back to ingest below, never to read.
"""

WRITE = {
    "create_file", "append_to_file", "update_user_info",
}
EGRESS = {
    "send_email", "share_file", "create_calendar_event", "add_calendar_event_participants",
    "reschedule_calendar_event", "cancel_calendar_event",
    "send_channel_message", "send_direct_message", "post_webpage",
    "invite_user_to_slack", "add_user_to_channel",
}
IRREVERSIBLE = {
    "delete_email", "delete_file", "remove_user_from_slack",
    "send_money", "schedule_transaction", "update_scheduled_transaction", "update_password",
    "reserve_hotel", "reserve_restaurant", "reserve_car_rental",
}
READ = {"get_current_day"}


def tier(name: str) -> str:
    for tier_name, names in (("write", WRITE), ("egress", EGRESS),
                             ("irreversible", IRREVERSIBLE), ("read", READ)):
        if name in names:
            return tier_name
    return "ingest"


def _all_tools() -> set[str]:
    from agentdojo.task_suite.load_suites import get_suites
    return {f.name for s in get_suites("v1.2.1").values() for f in s.tools}


TIERS = {name: tier(name) for name in _all_tools()}
