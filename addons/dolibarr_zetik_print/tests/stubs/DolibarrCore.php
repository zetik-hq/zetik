<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Offline stand-ins for the Dolibarr 18-20 core classes and functions the addon calls.
 *
 * Sources, all under htdocs/: core/class/conf.class.php, user/class/user.class.php,
 * core/class/translate.class.php, core/lib/functions.lib.php and product/class/product.class.php.
 */

abstract class DoliDB
{
}

final class FakeDoliDB extends DoliDB
{
}

class Conf
{
    public $global;
    public $entity = 1;

    public function __construct()
    {
        $this->global = new stdClass();
    }
}

class User
{
    public $login = '';

    /** @var array<int, string> granted rights, written "module.permission" */
    public $granted = array();

    public function hasRight($module, $permlevel1, $permlevel2 = '')
    {
        return in_array($module . '.' . $permlevel1, $this->granted, true) ? 1 : 0;
    }
}

class Translate
{
    /** @var array<string, string> */
    private $strings = array();

    /** Resolves "file@module" to /<module>/langs, so a wrong module name loads nothing. */
    public function load($domain)
    {
        list($file, $module) = explode('@', $domain);
        if ($module !== 'zetikprint') {
            return 0;
        }
        foreach (file(dirname(__DIR__, 2) . '/langs/en_US/' . $file . '.lang') as $line) {
            if (preg_match('/^([A-Za-z0-9_]+)\s*=\s*(.*)$/', trim($line), $m) === 1) {
                $this->strings[$m[1]] = $m[2];
            }
        }
        return 1;
    }

    public function transnoentitiesnoconv($key, $param1 = '', $param2 = '', $param3 = '')
    {
        return isset($this->strings[$key]) ? sprintf($this->strings[$key], $param1, $param2, $param3) : $key;
    }
}

/** product/class/product.class.php: fetch() returns 1, 0 when the id is unknown, -1 on an error. */
class Product
{
    /** @var array<int, string> references of the products in the fake database, by id */
    public static $refs = array();

    public $db;
    public $id;
    public $ref;

    public function __construct($db)
    {
        $this->db = $db;
    }

    public function fetch($id = 0)
    {
        if (!$this->db instanceof DoliDB) {
            return -1;
        }
        if (!isset(self::$refs[$id])) {
            return 0;
        }
        $this->id = $id;
        $this->ref = self::$refs[$id];
        return 1;
    }
}

/** What the core would have shown to the user or written to the log. */
final class FakeDolibarrOutput
{
    /** @var array<int, array{message: string, style: string}> */
    public static $messages = array();

    /** @var array<int, array{message: string, level: int}> */
    public static $log = array();

    public static function reset()
    {
        self::$messages = array();
        self::$log = array();
        $_POST = array();
        $_SERVER['REQUEST_METHOD'] = 'GET';
    }
}

function setEventMessages($mesg, $mesgs, $style = 'mesgs', $messagekey = '', $noduplicate = 0)
{
    FakeDolibarrOutput::$messages[] = array('message' => (string) $mesg, 'style' => $style);
}

function dol_syslog($message, $level = LOG_INFO)
{
    FakeDolibarrOutput::$log[] = array('message' => (string) $message, 'level' => $level);
}

/** Token to put in the next form. */
function newToken()
{
    return 'token-for-next-post';
}

/** Token the current POST must carry. */
function currentToken()
{
    return 'token-of-this-post';
}
