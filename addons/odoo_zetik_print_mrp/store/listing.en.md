# Thermal Labels: MRP

Store page: `static/description/index.html`. Version 1.1.0 for the Odoo versions listed in `scripts/erp_store_assets.py`.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Weigh a finished unit and print its label from the work order, on the printer of its work center.

## Description

Odoo puts the barcode of a PDF label in the file as an image. Once resized to the dots of a thermal printer, the bars can turn blurry and a scanner can refuse them. By default, the PDF also leaves Odoo as a download, so Odoo does not know whether the label was printed. With this module, Zetik Edge draws each bar on whole printer dots, and the result is written to the chatter of the manufacturing order.

The work order form reads the scale, shows whether the weight is stable, and prints the label. Without a scale, type the weight or use the theoretical one.

Set the printer pool and the scale on the work center. Its work orders print there by default.

## Screenshots

Taken on Odoo 18 with demonstration data and a simulated scale.

![Work order with the Weigh and Label panel](../static/description/weigh_and_label_screenshot.png)
![Work center with its printer pool and scale](../static/description/work_center.png)

## Requirements

- The Thermal Label Printing module and the Odoo Manufacturing app. This module installs itself when both are present.
- Zetik Edge on a Linux machine, on the same network as the printers. It is the print server that renders the labels.
- A thermal printer on your network that reads ZPL II. USB printers are not supported.
- To read weights, a scale connected to Zetik Edge.
- Odoo hosted on Odoo.sh or on your own server. Odoo Online cannot run Zetik, because it does not accept modules from the Odoo Apps Store.
- If Odoo cannot reach your network, as on Odoo.sh, a zetik-relay server that you host.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, the measured weight, and the output options to the Zetik Edge node you paired. It reads scale values from the same node.

## License and support

LGPL-3. Contact: oss@zetik.io.
