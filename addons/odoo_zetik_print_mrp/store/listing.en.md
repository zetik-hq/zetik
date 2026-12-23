# Zetik Print for Odoo Manufacturing

Store page: `static/description/index.html`. Version 1.0.0 for Odoo 16, 17, 18 and 19.

![Icon](../static/description/icon.png)
![Banner](../static/description/banner.png)

## Summary

Weigh a finished unit and print its label from the work order.

## Description

The work order form reads the scale, shows whether the weight is stable, and prints the label. Without a scale, type the weight or use the theoretical one.

Set the printer pool and the scale on the work center. Its work orders print there by default.

## Screenshots

Taken on Odoo 18 with demonstration data and a simulated scale.

![Work order with the Weigh and Label panel](../static/description/weigh_and_label_screenshot.png)
![Work center with its printer pool and scale](../static/description/work_center.png)

## Requirements

- The Zetik Industrial Thermal Printing module and the Odoo Manufacturing app. This module installs itself when both are present.
- A running Zetik Edge node, the print server you install on your own network.
- To read weights, a scale connected to Zetik Edge.

## Data sent to Zetik Edge

Odoo sends the printer pool, the template, the values of the fields you mapped, the measured weight, and the output options to the Zetik Edge node you paired. It reads scale values from the same node.

## License and support

LGPL-3. Contact: oss@zetik.io.
