<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Minimal offline stub of Dolibarr's DolibarrTriggers base class for unit tests.
 */

declare(strict_types=1);

if (!class_exists('DolibarrTriggers')) {
    abstract class DolibarrTriggers
    {
        public mixed $db;
        public string $family = '';
        public string $description = '';
        public string $version = '';
        public string $picto = '';
        public string $error = '';
        /** @var array<int, string> */
        public array $errors = [];

        public function __construct(mixed $db)
        {
            $this->db = $db;
        }

        public function getName(): string
        {
            return get_class($this);
        }

        public function getDesc(): string
        {
            return $this->description;
        }

        public function getVersion(): string
        {
            return $this->version;
        }

        abstract public function runTrigger(string $action, mixed $object, mixed $user, mixed $langs, mixed $conf): int;
    }
}
