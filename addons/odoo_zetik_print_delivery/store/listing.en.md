# Zetik Print for Odoo deliveries

Store page: `static/description/index.html`. Version 1.0.0 for Odoo 16, 17, 18 and 19.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Print the parcel label when a delivery is validated, with the Odoo A4 delivery slip alongside it.

## Description

Limit a print rule to the carriers you choose, so each carrier gets its own label template and printer pool. A checkbox adds the A4 delivery slip.

Validating the transfer starts the print. You can also print from the transfer yourself.

## Screenshots

Taken on Odoo 18 with demonstration data. The carrier shown is fictitious.

![Print rule with a carrier filter and the A4 delivery slip option](../static/description/delivery_rule_screenshot.png)
![Delivery order with the Print Zetik Labels button](../static/description/delivery_order.png)

## Requirements

- The Zetik Industrial Thermal Printing module and the Odoo Delivery module. This module installs itself when both are present.
- A running Zetik Edge node, the print server you install on your own network.

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, and the output options to the Zetik Edge node you paired. On a parcel label these values usually include the recipient name and address.

## License and support

LGPL-3. Contact: oss@zetik.io.
