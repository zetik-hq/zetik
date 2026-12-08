# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import logging

from odoo import _, api, fields, models
from odoo.exceptions import UserError

from ..core.pairing import PairingKeyError
from ..core.zetik_client import ZetikClientError, ZetikEdgeClient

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
                health = _derive_pool_health(live_printers)
                wear_alert = any(bool(p.get("wear_alert")) for p in live_printers)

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


def _derive_pool_health(live_printers):
    if not live_printers:
        return "unknown"
    statuses = [str(p.get("status", "")).upper() for p in live_printers]
    if all(s in ("READY", "IDLE", "ONLINE") for s in statuses):
        return "ready"
    if any(s in ("READY", "IDLE", "ONLINE") for s in statuses):
        return "degraded"
    return "offline"
