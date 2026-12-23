# Zetik Print for the Odoo Barcode app

Store page: `static/description/index.html`. Version 1.0.0 for Odoo 16, 17, 18 and 19.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Print and retry labels from the footer of the Barcode app, without leaving the operation.

## Description

- A Zetik Print button in the footer of a Barcode operation.
- A Retry Print button when a job fails.
- A notification with the result, with no page reload.

## Screenshots

This image shows the supervision screen of Zetik Edge, the print server that receives the jobs. It is not a screenshot of the Odoo Barcode app.

![Zetik Edge supervision screen with three printer pools](../static/description/edge_cockpit_screenshot.png)

## Requirements

- Odoo Enterprise with the Barcode app. This module does not install on Odoo Community.
- The Zetik Industrial Thermal Printing module.
- A running Zetik Edge node, the print server you install on your own network.

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. Zetik Edge returns the job status.

## License and support

LGPL-3. Contact: oss@zetik.io.
