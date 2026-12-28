# Thermal Label Printing

Store page: `static/description/index.html`, and `store/index-20.0.html` for Odoo 20.0. Version 1.1.0 for the Odoo versions listed in `scripts/erp_store_assets.py`.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Sharp ZPL labels from Odoo, with the result of each print in the chatter. Needs Zetik Edge on a Linux machine.

## Description

Odoo puts the barcode of a PDF label in the file as an image. The image is then resized to the dots of the thermal printer. The bars can lose their exact width and turn blurry, and a scanner can refuse the label. With this module, Zetik Edge draws each bar on whole printer dots and sends the label as ZPL II.

By default, a PDF label leaves Odoo as a download. After that, Odoo does not know whether it was printed. With this module, if the record has a chatter, each print adds a note to it: printed, or failed with the reason. A failed job has a Retry button in the Print Jobs list.

Pick a label template, choose the Odoo field behind each variable, and preview the label on a real record before you print. A supervisor can reprint a label after giving a reason, and the reprint is logged too.

Paste a single-use pairing key from Zetik Edge to connect Odoo. Each job then goes to the first printer pool set on the user, the work center, the operation type, the location or the warehouse. If none is set, the rule default applies.

Output formats: ZPL II (Zebra) and PDF/A.

## Screenshots

Taken on Odoo 18 with demonstration data.

![Mapping rule with the field mapper and a label preview](../static/description/label_mapper_screenshot.png)
![Package with its Zetik prints in the chatter](../static/description/pallet_chatter.png)
![List of print jobs](../static/description/print_jobs.png)
![Zetik Edge node after pairing](../static/description/edge_node.png)

## Requirements

- Zetik Edge on a Linux machine, on the same network as the printers. The processor is x86_64 or arm64. Zetik Edge is the print server that renders the labels and talks to the printers. Its Community edition is open source.
- A thermal printer on your network that reads ZPL II. USB printers are not supported.
- Odoo Community or Enterprise with the Inventory app.
- Odoo hosted on Odoo.sh or on your own server. Odoo Online cannot run Zetik, because it does not accept modules from the Odoo Apps Store.
- If Odoo cannot reach your network, as on Odoo.sh, a zetik-relay server that you host. Zetik Edge connects to it from the inside, so you open no inbound port.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Data sent to Zetik Edge

When you print or preview a label, Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. Mapped fields can hold personal data, such as a delivery address. Zetik Edge returns the job status. In relay mode, this traffic passes through the relay you configured.

## One message after the first print

When the first label of a database is printed, the user who started the print sees a message in Odoo. It says where to tell us about it: our GitHub Discussion, or oss@zetik.io. It appears once per database. The message sends nothing. The Discussion opens only if the user clicks the button.

## License and support

LGPL-3. Contact: oss@zetik.io.
