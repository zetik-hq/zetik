# Thermal Labels: Barcode

Store page: `static/description/index.html`. Version 1.1.1 for the Odoo versions listed in `scripts/erp_store_assets.py`.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Print and retry labels from the footer of the Barcode app, and see the result without leaving the operation.

## Description

Odoo puts the barcode of a PDF label in the file as an image. Once resized to the dots of a thermal printer, the bars can turn blurry and a scanner can refuse them. By default, the PDF also leaves Odoo as a download, so Odoo does not know whether the label was printed.

This module adds a print button to the Barcode app. Zetik Edge draws each bar on whole printer dots, and the operator sees the result on the same screen.

- A Zetik Print button in the footer of a Barcode operation.
- A Retry Print button when a job fails.
- A notification with the result, with no page reload.

## Screenshots

This image shows the supervision screen of Zetik Edge, the print server that receives the jobs. It is not a screenshot of the Odoo Barcode app.

![Zetik Edge supervision screen with three printer pools](../static/description/edge_cockpit_screenshot.png)

## Requirements

- The Thermal Label Printing module.
- Odoo Enterprise with the Barcode app. This module does not install on Odoo Community.
- Zetik Edge on a Linux machine, on the same network as the printers. It is the print server that renders the labels.
- A thermal printer on your network that reads ZPL II. USB printers are not supported.
- Odoo hosted on Odoo.sh or on your own server. Odoo Online cannot run Zetik, because it does not accept modules from the Odoo Apps Store.
- If Odoo cannot reach your network, as on Odoo.sh, a zetik-relay server that you host.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. Zetik Edge returns the job status.

## License and support

LGPL-3. Contact: oss@zetik.io.
