/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import { Component, onWillStart, onWillUnmount, onWillUpdateProps, useState } from "@odoo/owl";
import { registry } from "@web/core/registry";
import { useService } from "@web/core/utils/hooks";

import {
    appendPathSegment,
    buildPreviewRpcPayload,
    classifyDiagnostics,
    createDebouncer,
    formatRoutingLevelBadge,
    mergeSchemaWithMappings,
    popPathSegment,
} from "../../core/mapper_logic";
import { viewWidgetEntry } from "../../core/odoo_version_adapter";

export class ZetikVisualMapper extends Component {
    static template = "odoo_zetik_print.ZetikVisualMapper";
    static props = {
        record: { type: Object },
        readonly: { type: Boolean, optional: true },
    };

    setup() {
        this.orm = useService("orm");
        this.notification = useService("notification");
        this.fieldCache = new Map();

        this.state = useState({
            loading: false,
            saving: false,
            dirty: false,
            error: null,
            ruleId: this.currentRuleId,
            modelName: "",
            granularity: "record",
            lineField: "",
            qtyField: "quantity",
            template: null,
            formatters: [],
            rows: [],
            // Point-and-click field picker state
            pickerRowIndex: null,
            pickerTrail: [], // [{ model, segment, label }]
            pickerFields: [],
            pickerSearch: "",
            pickerLoading: false,
            // Test on a real record preview panel state
            sampleSearch: "",
            sampleRecords: [],
            selectedRecordId: null,
            selectedDpi: 203,
            lineIndex: 0,
            totalLabels: 0,
            previewLoading: false,
            previewError: null,
            previewPngBase64: "",
            previewWidthDots: 0,
            previewHeightDots: 0,
            previewVariables: {},
            resolvedPool: null,
            diagnostics: { errorCount: 0, warningCount: 0, items: [] },
        });

        this.debouncedRefreshPreview = createDebouncer(() => {
            this.refreshPreview();
        }, 300);

        onWillStart(async () => {
            if (this.currentRuleId) {
                await this.loadBootstrap(this.currentRuleId);
            }
        });

        onWillUpdateProps(async (nextProps) => {
            const nextId = nextProps.record && nextProps.record.resId;
            if (nextId && nextId !== this.state.ruleId) {
                await this.loadBootstrap(nextId);
            }
        });

        onWillUnmount(() => {
            this.debouncedRefreshPreview.cancel();
        });
    }

    get currentRuleId() {
        return this.props.record && this.props.record.resId ? this.props.record.resId : null;
    }

    get supportedDpis() {
        return (this.state.template && this.state.template.supported_dpi) || [203, 300, 600];
    }

    get filteredPickerFields() {
        const q = (this.state.pickerSearch || "").trim().toLowerCase();
        if (!q) {
            return this.state.pickerFields;
        }
        return this.state.pickerFields.filter(
            (f) =>
                f.name.toLowerCase().includes(q) ||
                f.string.toLowerCase().includes(q) ||
                f.type.toLowerCase().includes(q),
        );
    }

    get activePickerModel() {
        if (this.state.pickerTrail.length > 0) {
            return this.state.pickerTrail[this.state.pickerTrail.length - 1].model;
        }
        return this.state.modelName;
    }

    get activePickerPrefixPath() {
        return this.state.pickerTrail
            .map((step) => step.segment)
            .filter(Boolean)
            .join(".");
    }

    get routingBadge() {
        return formatRoutingLevelBadge(this.state.resolvedPool);
    }

    async loadBootstrap(ruleId) {
        this.state.loading = true;
        this.state.error = null;
        this.state.ruleId = ruleId;
        try {
            const data = await this.orm.call(
                "zetik.print.rule",
                "action_get_mapper_bootstrap",
                [[ruleId]],
            );
            this.state.modelName = data.model_name || "";
            this.state.granularity = data.granularity || "record";
            this.state.lineField = data.line_field || "";
            this.state.qtyField = data.qty_field || "quantity";
            this.state.template = data.template || null;
            this.state.formatters = data.formatters || [];
            this.state.rows = mergeSchemaWithMappings(data.schema || [], data.mappings || []);
            this.state.selectedDpi = (data.template && data.template.default_dpi) || 203;
            this.state.dirty = false;

            if (this.state.modelName) {
                await this.searchSampleRecords("");
            }
        } catch (err) {
            this.state.error = String((err && err.message) || err);
        } finally {
            this.state.loading = false;
        }
    }

    async loadModelFields(modelName, includeOne2many = false) {
        const cacheKey = `${modelName}:${includeOne2many ? "1" : "0"}`;
        if (this.fieldCache.has(cacheKey)) {
            return this.fieldCache.get(cacheKey);
        }
        const fields = await this.orm.call(
            "zetik.print.rule",
            "action_introspect_model_fields",
            [modelName, includeOne2many],
        );
        this.fieldCache.set(cacheKey, fields || []);
        return fields || [];
    }

    async openFieldPicker(rowIndex) {
        if (!this.state.modelName) {
            return;
        }
        this.state.pickerRowIndex = rowIndex;
        this.state.pickerSearch = "";
        this.state.pickerTrail = [{ model: this.state.modelName, segment: "", label: this.state.modelName }];
        await this.refreshPickerFields(this.state.modelName);
    }

    closeFieldPicker() {
        this.state.pickerRowIndex = null;
        this.state.pickerTrail = [];
        this.state.pickerFields = [];
        this.state.pickerSearch = "";
    }

    async refreshPickerFields(modelName) {
        this.state.pickerLoading = true;
        try {
            this.state.pickerFields = await this.loadModelFields(modelName, false);
        } finally {
            this.state.pickerLoading = false;
        }
    }

    async drillIntoRelation(field) {
        if (!field.traversable || !field.relation) {
            return;
        }
        this.state.pickerTrail.push({
            model: field.relation,
            segment: field.name,
            label: `${field.string} (${field.name})`,
        });
        this.state.pickerSearch = "";
        await this.refreshPickerFields(field.relation);
    }

    async navigatePickerBreadcrumb(trailIndex) {
        if (trailIndex < 0 || trailIndex >= this.state.pickerTrail.length) {
            return;
        }
        this.state.pickerTrail = this.state.pickerTrail.slice(0, trailIndex + 1);
        this.state.pickerSearch = "";
        await this.refreshPickerFields(this.activePickerModel);
    }

    selectPickerField(field) {
        const rowIndex = this.state.pickerRowIndex;
        if (rowIndex === null || !this.state.rows[rowIndex]) {
            return;
        }
        const fullPath = appendPathSegment(this.activePickerPrefixPath, field.name);
        this.state.rows[rowIndex].field_path = fullPath;
        this.state.dirty = true;
        this.closeFieldPicker();
        this.schedulePreviewRefresh();
    }

    clearRowFieldPath(rowIndex) {
        if (!this.state.rows[rowIndex]) {
            return;
        }
        this.state.rows[rowIndex].field_path = "";
        this.state.dirty = true;
        this.schedulePreviewRefresh();
    }

    popRowFieldSegment(rowIndex) {
        if (!this.state.rows[rowIndex]) {
            return;
        }
        try {
            this.state.rows[rowIndex].field_path = popPathSegment(this.state.rows[rowIndex].field_path);
            this.state.dirty = true;
            this.schedulePreviewRefresh();
        } catch {
            this.state.rows[rowIndex].field_path = "";
        }
    }

    onRowInputChange(rowIndex, fieldKey, event) {
        if (!this.state.rows[rowIndex]) {
            return;
        }
        this.state.rows[rowIndex][fieldKey] = event.target.value;
        this.state.dirty = true;
        this.schedulePreviewRefresh();
    }

    onGranularityChange(event) {
        this.state.granularity = event.target.value;
        this.state.lineIndex = 0;
        this.state.dirty = true;
        this.schedulePreviewRefresh();
    }

    onLineFieldChange(event) {
        this.state.lineField = event.target.value;
        this.state.lineIndex = 0;
        this.state.dirty = true;
        this.schedulePreviewRefresh();
    }

    onQtyFieldChange(event) {
        this.state.qtyField = event.target.value;
        this.state.lineIndex = 0;
        this.state.dirty = true;
        this.schedulePreviewRefresh();
    }

    async saveMappings() {
        if (!this.state.ruleId) {
            return;
        }
        this.state.saving = true;
        try {
            const updated = await this.orm.call(
                "zetik.print.rule",
                "action_save_visual_mappings",
                [
                    [this.state.ruleId],
                    this.state.rows,
                    this.state.granularity,
                    this.state.lineField,
                    this.state.qtyField,
                ],
            );
            this.state.rows = mergeSchemaWithMappings(updated.schema || [], updated.mappings || []);
            this.state.dirty = false;
            this.notification.add("Zetik field mappings saved.", { type: "success" });
        } catch (err) {
            this.notification.add(
                `Failed to save mappings: ${(err && err.message) || err}`,
                { type: "danger" },
            );
        } finally {
            this.state.saving = false;
        }
    }

    async searchSampleRecords(term) {
        if (!this.state.ruleId) {
            return;
        }
        this.state.sampleSearch = term;
        try {
            const records = await this.orm.call(
                "zetik.print.rule",
                "action_search_sample_records",
                [[this.state.ruleId], term, 20],
            );
            this.state.sampleRecords = records || [];
            if (!this.state.selectedRecordId && this.state.sampleRecords.length > 0) {
                this.state.selectedRecordId = this.state.sampleRecords[0].id;
                this.schedulePreviewRefresh();
            }
        } catch {
            this.state.sampleRecords = [];
        }
    }

    onSampleRecordChange(event) {
        const val = Number(event.target.value) || null;
        this.state.selectedRecordId = val;
        this.state.lineIndex = 0;
        this.schedulePreviewRefresh();
    }

    onSelectDpi(dpi) {
        this.state.selectedDpi = Number(dpi);
        this.schedulePreviewRefresh();
    }

    stepLine(delta) {
        const next = Math.max(0, Math.min(this.state.lineIndex + delta, Math.max(0, this.state.totalLabels - 1)));
        if (next !== this.state.lineIndex) {
            this.state.lineIndex = next;
            this.schedulePreviewRefresh();
        }
    }

    schedulePreviewRefresh() {
        if (!this.state.ruleId || !this.state.selectedRecordId) {
            return;
        }
        this.debouncedRefreshPreview();
    }

    async refreshPreview() {
        if (!this.state.ruleId || !this.state.selectedRecordId) {
            return;
        }
        this.state.previewLoading = true;
        this.state.previewError = null;

        const payload = buildPreviewRpcPayload({
            recordId: this.state.selectedRecordId,
            dpi: this.state.selectedDpi,
            lineIndex: this.state.lineIndex,
            granularity: this.state.granularity,
            lineField: this.state.lineField,
            qtyField: this.state.qtyField,
            rows: this.state.rows,
        });

        try {
            const result = await this.orm.call(
                "zetik.print.rule",
                "action_preview_for_record",
                [[this.state.ruleId]],
                payload,
            );
            this.state.resolvedPool = result.resolved_pool || null;
            this.state.lineIndex = Number(result.line_index || 0);
            this.state.totalLabels = Number(result.total_labels || 0);
            this.state.previewVariables = result.variables || {};
            this.state.diagnostics = classifyDiagnostics(result.diagnostics || []);

            if (result.error) {
                this.state.previewError = result.error;
                this.state.previewPngBase64 = "";
            } else {
                this.state.previewError = null;
                this.state.previewPngBase64 = result.png_base64 || "";
                this.state.previewWidthDots = Number(result.width_dots || 0);
                this.state.previewHeightDots = Number(result.height_dots || 0);
            }
        } catch (err) {
            this.state.previewError = String((err && err.message) || err);
            this.state.previewPngBase64 = "";
        } finally {
            this.state.previewLoading = false;
        }
    }
}

registry.category("view_widgets").add("zetik_visual_mapper", viewWidgetEntry(ZetikVisualMapper));
