# Thermal Labels: Delivery

Store page: `static/description/index.html`. Version 1.1.0 for the Odoo versions listed in `scripts/erp_store_assets.py`.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Print the parcel labels when a delivery is validated, with print rules for each carrier.

## Description

Odoo puts the barcode of a PDF label in the file as an image. Once resized to the dots of a thermal printer, the bars can turn blurry and a scanner can refuse them. By default, the PDF also leaves Odoo as a download, so Odoo does not know whether the label was printed. With this module, Zetik Edge draws each bar on whole printer dots, and the result is written to the chatter of the transfer.

Limit a print rule to the carriers you choose, so each carrier gets its own label template and printer pool. A checkbox adds the Odoo A4 delivery slip to the manual print button.

Validating the transfer prints the labels of every matching rule. You can also print them yourself with the Print Zetik Labels button.

With the option on the rule, you also get the Odoo A4 delivery slip when you click Print Zetik Labels. Validating the transfer prints only the labels. From Odoo 17.0 on, to print the slip on validation, tick Delivery Slip in the Hardware tab of the Odoo operation type. On Odoo 16.0, the slip does not come out by itself: Odoo 16.0 has no option for it.

## Screenshots

Taken on Odoo 18 with demonstration data. The carrier shown is fictitious.

![Print rule with a carrier filter and the option that adds the A4 delivery slip to the manual button](../static/description/delivery_rule_screenshot.png)
![Delivery order with the Print Zetik Labels button](../static/description/delivery_order.png)

## Requirements

- The Thermal Label Printing module, and the Delivery Methods option of the Inventory app. This module installs itself when both are active.
- Zetik Edge on a Linux machine, on the same network as the printers. It is the print server that renders the labels.
- A thermal printer on your network that reads ZPL II. USB printers are not supported.
- Odoo hosted on Odoo.sh or on your own server. Odoo Online cannot run Zetik, because it does not accept modules from the Odoo Apps Store.
- If Odoo cannot reach your network, as on Odoo.sh, a zetik-relay server that you host.

## Documentation

https://docs.zetik.io/connect-your-erp-or-machines/odoo/

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. On a parcel label these values usually include the recipient name and address.

## License and support

LGPL-3. Contact: oss@zetik.io.
