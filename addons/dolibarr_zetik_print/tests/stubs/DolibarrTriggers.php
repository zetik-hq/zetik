<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Offline stub of Dolibarr's DolibarrTriggers base class for unit tests.
 *
 * Signatures and untyped properties mirror htdocs/core/triggers/dolibarrtriggers.class.php,
 * whose abstract runTrigger() is identical from Dolibarr 18.0 to 22.0. Copy the core here,
 * never the addon: a stub that follows the addon hides a fatal incompatibility.
 */

require_once __DIR__ . '/DolibarrCore.php';

if (!class_exists('DolibarrTriggers')) {
    abstract class DolibarrTriggers
    {
        protected $db;
        public $name = '';
        public $description = '';
        public $version = 'development';
        public $picto = 'technic';
        public $family = '';
        public $error = '';
        public $errors = array();

        public function __construct(DoliDB $db)
        {
            $this->db = $db;
            if (empty($this->name)) {
                $this->name = preg_replace('/^Interface/i', '', get_class($this));
            }
        }

        public function getName()
        {
            return $this->name;
        }

        public function getDesc()
        {
            return $this->description;
        }

        public function getVersion()
        {
            return $this->version;
        }

        abstract public function runTrigger($action, $object, User $user, Translate $langs, Conf $conf);
    }
}
