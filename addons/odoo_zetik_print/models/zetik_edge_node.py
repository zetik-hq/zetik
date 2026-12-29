# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import logging
from urllib.parse import urlparse

from markupsafe import Markup
from odoo import _, api, fields, models
from odoo.exceptions import UserError

from ..core.chatter import render_hardware_alert_badge
from ..core.pairing import PairingKeyError
from ..core.pool_health import derive_pool_health, has_wear_alert
from ..core.preview import is_relay_fallback_eligible
from ..core.webhooks import build_bus_notification_payload
from ..core.zetik_client import ZetikClientError, ZetikEdgeClient, ZetikTransportError
from .first_print import announce_first_print

_logger = logging.getLogger(__name__)


class ZetikEdgeNode(models.Model):
    _name = "zetik.edge.node"
    _description = "Zetik Edge Node"
    _inherit = ["mail.thread"]
    _order = "name, id"

    name = fields.Char(required=True, tracking=True)
    active = fields.Boolean(default=True)
    node_id = fields.Char(
        string="Node ID",
        index=True,
        readonly=True,
        copy=False,
        help="Stable Edge Node identifier returned during 1-click pairing.",
    )
    connection_mode = fields.Selection(
        selection=[
            ("lan", "Direct LAN (< 5 ms)"),
            ("cloud_relay", "Odoo.sh / Cloud Relay (HTTPS 443)"),
        ],
        default="lan",
        required=True,
        tracking=True,
    )
    edge_url = fields.Char(
        string="Local Edge URL",
        help="Direct LAN URL of zetik-edge (e.g., http://192.168.10.25:4175).",
    )
    relay_url = fields.Char(
        string="Cloud Relay URL",
        help="Outbound TLS 1.3 zetik-relay URL used in Cloud Relay mode.",
    )
    station_url = fields.Char(
        string="Local Zetik Station URL",
        help="Optional local Zetik Station URL linked from red Chatter failure alerts.",
    )
    pairing_key_input = fields.Char(
        string="Pairing Key (ztk_pair_...)",
        groups="odoo_zetik_print.group_zetik_admin",
        copy=False,
        help="Paste a single-use Pairing Key minted by zetik-edge and click Pair Edge Node.",
    )
    api_key = fields.Char(
        string="Connector API Key",
        groups="odoo_zetik_print.group_zetik_admin",
        copy=False,
        help="Least-privilege connector-scoped Bearer token issued by zetik-edge.",
    )
    api_key_id = fields.Char(
        string="API Key ID",
        groups="odoo_zetik_print.group_zetik_admin",
        readonly=True,
        copy=False,
    )
    webhook_secret = fields.Char(
        string="Webhook HMAC Secret",
        groups="odoo_zetik_print.group_zetik_admin",
        copy=False,
        help="HMAC-SHA256 secret used to verify out-of-band webhooks from zetik-edge.",
    )
    verify_tls = fields.Boolean(string="Verify TLS Certificates", default=True)
    sscc_pool_id = fields.Char(
        string="SSCC-18 Serial Pool ID",
        default="sscc-default",
        help="Serial pool identifier on zetik-edge used for gap-free SSCC-18 pallet allocation.",
    )
    sscc_extension_digit = fields.Integer(
        string="SSCC-18 Extension Digit",
        default=0,
        help="GS1 SSCC-18 extension digit (0-9) used when allocating new pallet SSCCs.",
    )
    sscc_company_prefix = fields.Char(
        string="GS1 Company Prefix",
        default="0000000",
        help="6- to 12-digit GS1 Company Prefix passed to zetik-edge during SSCC-18 allocation.",
    )
    status = fields.Selection(
        selection=[
            ("unpaired", "Unpaired"),
            ("online", "Online"),
            ("offline", "Offline"),
            ("error", "Error"),
        ],
        default="unpaired",
        readonly=True,
        tracking=True,
    )
    last_sync_at = fields.Datetime(readonly=True)
    last_error = fields.Text(readonly=True)
    pool_ids = fields.One2many("zetik.printer.pool", "edge_node_id", string="Printer Pools")
    template_ids = fields.One2many("zetik.template", "edge_node_id", string="Templates")

    def _effective_station_url(self):
        self.ensure_one()
        return self.station_url or self.edge_url or None

    def _can_fall_back_to_lan(self, err):
        """Whether only the cloud relay failed, so that a browser in the warehouse can still print."""
        self.ensure_one()
        return is_relay_fallback_eligible(
            self.connection_mode,
            self.edge_url,
            status_code=getattr(err, "status_code", None),
            is_transport_error=isinstance(err, ZetikTransportError),
        )

    def _build_client(self):
        """Build an authenticated `ZetikEdgeClient` using sudo-protected connector credentials."""
        self.ensure_one()
        node_sudo = self.sudo()
        if not node_sudo.api_key:
            raise UserError(
                _("Edge Node '%s' is not paired yet. Paste a Pairing Key first.") % self.name
            )
        if not node_sudo.edge_url:
            raise UserError(_("Edge Node '%s' is missing a Local Edge URL.") % self.name)
        return ZetikEdgeClient(
            base_url=node_sudo.edge_url,
            api_key=node_sudo.api_key,
            connection_mode=node_sudo.connection_mode,
            node_id=node_sudo.node_id,
            relay_url=node_sudo.relay_url or None,
            verify_tls=node_sudo.verify_tls,
        )

    def action_pair(self):
        """Exchange the pasted single-use `ztk_pair_...` key for a connector API key."""
        self.ensure_one()
        if not self.env.user.has_group("odoo_zetik_print.group_zetik_admin"):
            raise UserError(_("Only Zetik Administrators can pair an Edge Node."))
        pairing_key = (self.pairing_key_input or "").strip()
        if not pairing_key:
            raise UserError(_("Please paste a valid ztk_pair_... Pairing Key before pairing."))

        connector_name = f"odoo:{self.env.cr.dbname}"
        try:
            response = ZetikEdgeClient.pair(
                pairing_key,
                connector_name=connector_name,
                verify_tls=self.verify_tls,
            )
        except (PairingKeyError, ZetikClientError) as err:
            self.write({"status": "error", "last_error": str(err)})
            raise UserError(_("Pairing failed: %s") % err) from err

        mode = "cloud_relay" if response.get("relay_url") else "lan"
        self.write(
            {
                "node_id": response.get("node_id"),
                "edge_url": response.get("edge_url"),
                "relay_url": response.get("relay_url") or False,
                "connection_mode": mode,
                "api_key": response.get("api_key"),
                "api_key_id": response.get("api_key_id"),
                "webhook_secret": response.get("webhook_secret"),
                "pairing_key_input": False,
                "status": "online",
                "last_error": False,
                "last_sync_at": fields.Datetime.now(),
            }
        )
        self.action_sync_all()
        return True

    def action_sync_pools(self):
        """Synchronize Printer Pools and live printer health from `zetik-edge`."""
        Pool = self.env["zetik.printer.pool"].sudo()
        for node in self:
            try:
                client = node._build_client()
                overviews = client.list_pools()
            except ZetikClientError as err:
                node.sudo().write({"status": "offline", "last_error": str(err)})
                raise UserError(_("Failed to sync pools from '%s': %s") % (node.name, err)) from err

            now = fields.Datetime.now()
            seen_pool_ids = set()
            for overview in overviews:
                pool_meta = overview.get("pool") or {}
                remote_id = pool_meta.get("id")
                if not remote_id:
                    continue
                seen_pool_ids.add(remote_id)
                endpoints = overview.get("endpoints") or []
                live_printers = overview.get("live_printers") or []

                primary = next(
                    (ep.get("id") for ep in endpoints if str(ep.get("role", "")).upper() == "PRIMARY"),
                    "",
                )
                standbys = [
                    str(ep.get("id"))
                    for ep in endpoints
                    if str(ep.get("role", "")).upper() != "PRIMARY" and ep.get("id")
                ]
                health = derive_pool_health(live_printers)
                wear_alert = has_wear_alert(live_printers)

                vals = {
                    "name": pool_meta.get("name") or remote_id,
                    "edge_node_id": node.id,
                    "pool_id": remote_id,
                    "failover_policy": pool_meta.get("failover_policy") or "",
                    "health_status": health,
                    "primary_printer": primary or "",
                    "standby_printers": ", ".join(standbys),
                    "printers_json": json.dumps(live_printers, sort_keys=True),
                    "wear_alert_active": wear_alert,
                    "last_sync_at": now,
                    "active": True,
                }
                existing = Pool.search(
                    [("edge_node_id", "=", node.id), ("pool_id", "=", remote_id)],
                    limit=1,
                )
                if existing:
                    existing.write(vals)
                else:
                    Pool.create(vals)

            node.sudo().write(
                {"status": "online", "last_error": False, "last_sync_at": now}
            )
        return True

    def action_sync_templates(self):
        """Synchronize approved templates and their variable schemas from `zetik-edge`."""
        Template = self.env["zetik.template"].sudo()
        for node in self:
            try:
                client = node._build_client()
                templates = client.list_templates()
            except ZetikClientError as err:
                node.sudo().write({"status": "offline", "last_error": str(err)})
                raise UserError(
                    _("Failed to sync templates from '%s': %s") % (node.name, err)
                ) from err

            now = fields.Datetime.now()
            for tpl in templates:
                remote_id = tpl.get("id")
                if not remote_id:
                    continue
                schema = {}
                try:
                    schema = client.get_template_schema(remote_id)
                except ZetikClientError as err:
                    _logger.warning(
                        "Unable to fetch schema for template %s on node %s: %s",
                        remote_id,
                        node.node_id,
                        err,
                    )

                canvas = schema.get("canvas") or {}
                supported_dpi = schema.get("supported_dpi") or [203, 300, 600]
                variables = schema.get("variables") or []
                vals = {
                    "name": schema.get("name") or tpl.get("name") or remote_id,
                    "edge_node_id": node.id,
                    "template_id": remote_id,
                    "slug": schema.get("slug") or tpl.get("slug") or "",
                    "active_commit_id": schema.get("active_commit_id")
                    or tpl.get("active_commit_id")
                    or "",
                    "ir_version": schema.get("ir_version") or "1.0",
                    "width_um": int(canvas.get("width_um") or 0),
                    "height_um": int(canvas.get("height_um") or 0),
                    "gap_um": int(canvas.get("gap_um") or 0),
                    "default_dpi": int(supported_dpi[0]) if supported_dpi else 203,
                    "supported_dpi_json": json.dumps(supported_dpi),
                    "variable_schema_json": json.dumps(variables, sort_keys=True),
                    "last_sync_at": now,
                    "active": True,
                }
                existing = Template.search(
                    [("edge_node_id", "=", node.id), ("template_id", "=", remote_id)],
                    limit=1,
                )
                if existing:
                    existing.write(vals)
                else:
                    Template.create(vals)

            node.sudo().write(
                {"status": "online", "last_error": False, "last_sync_at": now}
            )
        return True

    def action_sync_all(self):
        """Synchronize both Printer Pools and approved templates in one click."""
        self.action_sync_pools()
        self.action_sync_templates()
        return True

    def action_register_webhook(self):
        """Register Odoo's `/zetik/webhook/event` callback and CORS origin on `zetik-edge`."""
        base_url = (
            self.env["ir.config_parameter"].sudo().get_param("web.base.url") or ""
        ).strip().rstrip("/")
        if not base_url:
            raise UserError(_("Odoo system parameter 'web.base.url' is not configured."))
        parsed = urlparse(base_url)
        origin = f"{parsed.scheme}://{parsed.netloc}" if parsed.scheme and parsed.netloc else ""
        callback_url = f"{base_url}/zetik/webhook/event"

        for node in self:
            if not self.env.user.has_group("odoo_zetik_print.group_zetik_admin"):
                raise UserError(_("Only Zetik Administrators can register Edge webhooks."))
            try:
                client = node._build_client()
                client.register_odoo_webhook(
                    callback_url=callback_url,
                    allowed_origins=[origin] if origin else [],
                    enabled=True,
                    webhook_secret=node.sudo().webhook_secret or None,
                )
            except ZetikClientError as err:
                raise UserError(
                    _("Failed to register Odoo webhook on '%s': %s") % (node.name, err)
                ) from err
        return True

    def _broadcast_bus_event(self, bus_payload):
        """Push a live `zetik_edge_event` notification over `bus.bus` to active Zetik users."""
        if "bus.bus" not in self.env:
            return
        group = self.env.ref("odoo_zetik_print.group_zetik_operator", raise_if_not_found=False)
        # Until Odoo 18, `users` also holds the users who get the group from a higher one.
        members_field = "all_user_ids" if "all_user_ids" in self.env["res.groups"]._fields else "users"
        partners = group[members_field].mapped("partner_id") if group else self.env["res.partner"]
        Bus = self.env["bus.bus"].sudo()
        for partner in partners:
            Bus._sendone(partner, "zetik_edge_event", bus_payload)

    def _handle_webhook_event(self, event):
        """Apply a verified `WebhookEvent` to pools/jobs, post Chatter alerts, and broadcast on `bus.bus`."""
        self.ensure_one()
        node_sudo = self.sudo()
        Pool = self.env["zetik.printer.pool"].sudo()
        Job = self.env["zetik.print.job"].sudo()

        pool = None
        if event.pool_id:
            pool = Pool.search(
                [("edge_node_id", "=", node_sudo.id), ("pool_id", "=", event.pool_id)],
                limit=1,
            )

        updated_pool = False
        updated_job = False
        now = fields.Datetime.now()

        if pool:
            if event.event_type == "printer_faulted":
                pool.write({"health_status": "degraded", "last_sync_at": now})
                updated_pool = True
            elif event.event_type == "failover_triggered":
                pool.write({"health_status": "degraded", "last_sync_at": now})
                updated_pool = True
            elif event.event_type == "wear_alert":
                pool.write({"wear_alert_active": True, "last_sync_at": now})
                updated_pool = True
            elif event.event_type == "pool_state":
                raw_state = str(event.data.get("state") or event.data.get("health_status") or "").lower()
                if raw_state in ("ready", "degraded", "offline", "unknown"):
                    pool.write({"health_status": raw_state, "last_sync_at": now})
                    updated_pool = True

        job = None
        if event.job_id:
            job = Job.search(
                [("edge_node_id", "=", node_sudo.id), ("remote_job_id", "=", event.job_id)],
                limit=1,
            )
            if job and event.event_type == "job_completed":
                was_completed = job.status == "completed"
                updates = {"status": "completed", "error_message": False, "next_step": False}
                if event.data.get("printed_by_printer"):
                    updates["printed_by_printer_json"] = json.dumps(
                        event.data["printed_by_printer"], sort_keys=True
                    )
                if event.data.get("total_labels"):
                    updates["total_labels"] = int(event.data["total_labels"])
                job.write(updates)
                updated_job = True
                # Zetik Edge can send an event again, long after the print.
                if not was_completed:
                    announce_first_print(job, {"status": "completed"})

        pool_name = pool.name if pool else (event.pool_id or node_sudo.name)
        bus_payload = build_bus_notification_payload(event, pool_name=pool_name)

        if event.event_type in ("printer_faulted", "failover_triggered", "wear_alert"):
            badge_html = render_hardware_alert_badge(
                event_type=event.event_type,
                pool_name=pool_name,
                message=bus_payload["message"],
                printer_id=event.printer_id,
                event_id=event.event_id,
            )
            node_sudo.message_post(body=Markup(badge_html), subtype_xmlid="mail.mt_note")
            if job:
                source_rec = job._get_source_record()
                if source_rec and hasattr(source_rec, "message_post"):
                    source_rec.message_post(body=Markup(badge_html), subtype_xmlid="mail.mt_note")

        node_sudo._broadcast_bus_event(bus_payload)
        return {"pool_updated": updated_pool, "job_updated": updated_job}
