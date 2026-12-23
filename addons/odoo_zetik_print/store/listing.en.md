# Zetik Industrial Thermal Printing

Store page: `static/description/index.html`. Version 1.0.0 for Odoo 16, 17, 18 and 19.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Print GS1 and SSCC-18 labels from Odoo on your own thermal printers.

## Description

Pick a label template, choose the Odoo field behind each variable, and preview the label on a real record before you print.

Each print is written to the chatter of the record. A supervisor can reprint a label after giving a reason, and the reprint is logged too.

Paste a single-use pairing key from Zetik Edge to connect Odoo. Each job then goes to the first printer pool set on the user, the work center, the operation type, the location or the warehouse. If none is set, the rule default applies.

Output formats: ZPL II (Zebra), TSPL2 (TSC), SBPL (SATO), DPL (Datamax) and PDF/A.

## Screenshots

Taken on Odoo 18 with demonstration data.

![Mapping rule with the field mapper and a label preview](../static/description/label_mapper_screenshot.png)
![Package with its Zetik prints in the chatter](../static/description/pallet_chatter.png)
![List of print jobs](../static/description/print_jobs.png)
![Zetik Edge node after pairing](../static/description/edge_node.png)

## Requirements

- Odoo Community or Enterprise with the Inventory app.
- A running Zetik Edge node. Zetik Edge is the print server that renders the labels and talks to the printers. You install it on your own network. Its Community edition is open source.

## Data sent to Zetik Edge

When you print or preview a label, Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. Mapped fields can hold personal data, such as a delivery address. Zetik Edge returns the job status. In relay mode, this traffic passes through the relay you configured.

## License and support

LGPL-3. Contact: oss@zetik.io.
