/** @odoo-module **/
// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

export const FIRST_PRINT_NOTIFICATION_TYPE = "zetik_first_print";

const DISCUSSION_URL = "https://github.com/zetik-hq/zetik/discussions/1";

/**
 * The one-time message of the first completed print, as `notification.add` takes it.
 * Odoo 20 cuts a notification after 2 lines: a longer text would hide the email address.
 *
 * @param {(url: string, target: string, features: string) => void} openWindow
 */
export function firstPrintNotification(openWindow) {
    return {
        message: "Tell us about it: oss@zetik.io",
        options: {
            title: "Your first label is printed",
            type: "success",
            sticky: true,
            buttons: [
                {
                    name: "Open the Discussion",
                    primary: true,
                    onClick: () => openWindow(DISCUSSION_URL, "_blank", "noopener"),
                },
            ],
        },
    };
}
