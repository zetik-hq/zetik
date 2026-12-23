<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Minimal offline stub of Dolibarr's DolibarrModules base class for unit tests.
 */

declare(strict_types=1);

if (!class_exists('DolibarrModules')) {
    class DolibarrModules
    {
        public mixed $db;
        public int $numero = 0;
        public string $rights_class = '';
        public string $family = '';
        public int $module_position = 500;
        public string $name = '';
        public string $description = '';
        public string $descriptionlong = '';
        public string $editor_name = '';
        public string $editor_url = '';
        public string $version = '';
        public string $const_name = '';
        public string $picto = '';
        /** @var array<string, mixed> */
        public array $module_parts = [];
        /** @var array<int, string> */
        public array $dirs = [];
        /** @var array<int, string> */
        public array $config_page_url = [];
        public bool $hidden = false;
        /** @var array<int, string> */
        public array $depends = [];
        /** @var array<int, string> */
        public array $requiredby = [];
        /** @var array<int, string> */
        public array $conflictwith = [];
        /** @var array<int, string> */
        public array $langfiles = [];
        /** @var array<int, int> */
        public array $phpmin = [7, 4];
        /** @var array<int, int> */
        public array $need_dolibarr_version = [18, 0];
        /** @var array<int, array<int, mixed>> */
        public array $const = [];
        /** @var array<int, mixed> */
        public array $tabs = [];
        /** @var array<string, mixed> */
        public array $dictionaries = [];
        /** @var array<int, mixed> */
        public array $boxes = [];
        /** @var array<int, mixed> */
        public array $cronjobs = [];
        /** @var array<int, mixed> */
        public array $rights = [];
        /** @var array<int, mixed> */
        public array $menu = [];
        public string $license = '';

        public function __construct(mixed $db)
        {
            $this->db = $db;
        }

        // Untyped like the real DolibarrModules, so an incompatible override is fatal here too.
        public function init($options = '')
        {
            return 1;
        }

        public function remove($options = '')
        {
            return 1;
        }

        /**
         * @param array<int, array<int, string>> $sql
         */
        protected function _init(array $sql, string $options = ''): int
        {
            return 1;
        }

        /**
         * @param array<int, array<int, string>> $sql
         */
        protected function _remove(array $sql, string $options = ''): int
        {
            return 1;
        }
    }
}
