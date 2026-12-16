<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Dolibarr module descriptor for Zetik Print Connector (dolibarr_zetik_print).
 */

declare(strict_types=1);

if (!class_exists('DolibarrModules')) {
    $dolModulesPath = defined('DOL_DOCUMENT_ROOT') ? DOL_DOCUMENT_ROOT . '/core/modules/DolibarrModules.class.php' : '';
    if ($dolModulesPath !== '' && file_exists($dolModulesPath)) {
        require_once $dolModulesPath;
    }
}

class modZetikPrint extends DolibarrModules
{
    public function __construct(mixed $db)
    {
        parent::__construct($db);

        $this->numero = 500420;
        $this->rights_class = 'zetikprint';
        $this->family = 'interface';
        $this->module_position = 500;
        $this->name = 'ZetikPrint';
        $this->description = 'Direct thermal label printing from Dolibarr to Zetik Edge';
        $this->descriptionlong = 'Open-source GPL-3.0-or-later Dolibarr module connecting shipments, orders, products, stock movements, and manufacturing orders to Zetik Edge via 1-click pairing and deterministic REST print dispatch.';
        $this->editor_name = 'Zetik';
        $this->editor_url = 'https://zetik.io';
        $this->version = '1.0.0';
        $this->license = 'GPL-3.0-or-later';
        $this->const_name = 'MAIN_MODULE_ZETIKPRINT';
        $this->picto = 'fa-print';

        $this->module_parts = [
            'triggers' => 1,
            'hooks' => [
                'expeditioncard',
                'ordercard',
                'productcard',
                'mocard',
            ],
        ];

        $this->dirs = [];
        $this->config_page_url = ['setup.php@dolibarr_zetik_print'];
        $this->hidden = false;
        $this->depends = [];
        $this->requiredby = [];
        $this->conflictwith = [];
        $this->langfiles = ['zetikprint@dolibarr_zetik_print'];
        $this->phpmin = [8, 1];
        $this->need_dolibarr_version = [18, 0];

        $this->const = [
            [
                'ZETIK_CONNECTION_MODE',
                'chaine',
                'lan',
                'Zetik Edge connection mode (lan or cloud_relay)',
                0,
                'current',
                1,
            ],
            [
                'ZETIK_DEFAULT_FORMAT',
                'chaine',
                'ZPL2',
                'Default Zetik thermal printer format',
                0,
                'current',
                1,
            ],
            [
                'ZETIK_VERIFY_TLS',
                'chaine',
                '1',
                'Verify TLS certificates when calling Zetik Edge',
                0,
                'current',
                1,
            ],
        ];

        $this->tabs = [];
        $this->dictionaries = [];
        $this->boxes = [];
        $this->cronjobs = [];
        $this->rights = [];
        $this->menu = [];
    }

    public function init(string $options = ''): int
    {
        return $this->_init([], $options);
    }

    public function remove(string $options = ''): int
    {
        return $this->_remove([], $options);
    }
}
