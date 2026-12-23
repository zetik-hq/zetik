<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Dolibarr admin setup page for Zetik Print Connector:
 *   - 1-click pairing against POST /api/v1/auth/pair
 *   - Connector settings and JSON event-to-pool/template mappings
 *   - Live healthz connection test
 */

declare(strict_types=1);

// Load Dolibarr environment from standard custom/ or htdocs/ module paths.
$res = 0;
if (!$res && file_exists('../main.inc.php')) {
    $res = include '../main.inc.php';
}
if (!$res && file_exists('../../main.inc.php')) {
    $res = include '../../main.inc.php';
}
if (!$res && file_exists('../../../main.inc.php')) {
    $res = include '../../../main.inc.php';
}
if (!$res) {
    die('Include of Dolibarr main.inc.php failed');
}

require_once DOL_DOCUMENT_ROOT . '/core/lib/admin.lib.php';
require_once dirname(__DIR__) . '/class/ZetikAdminGuard.php';
require_once dirname(__DIR__) . '/class/ZetikConfig.php';
require_once dirname(__DIR__) . '/class/ZetikEdgeClient.php';
require_once dirname(__DIR__) . '/class/ZetikOldInstall.php';
require_once dirname(__DIR__) . '/class/ZetikPayloadMapper.php';

/** @var Translate $langs */
/** @var User $user */
/** @var Conf $conf */
/** @var DoliDB $db */

$langs->loadLangs(['admin', 'zetikprint@zetikprint']);

if (!$user->admin) {
    accessforbidden();
}

$rawAction = (string) GETPOST('action', 'aZ09');
$action = '';
if (ZetikAdminGuard::isMutatingAction($rawAction)) {
    try {
        ZetikAdminGuard::verifyPostAndCsrf(
            (string) ($_SERVER['REQUEST_METHOD'] ?? ''),
            (string) ($_POST['token'] ?? ''),
            // Not newToken(): Dolibarr may already have replaced it with the token of the next form.
            (string) currentToken()
        );
        $action = (string) GETPOST('action', 'aZ09', 2);
    } catch (ZetikCsrfException $err) {
        setEventMessages($err->getMessage(), null, 'errors');
    }
}

if ($action === 'pair') {
    $pairingKey = trim((string) GETPOST('zetik_pairing_key', 'restricthtml', 2));
    $connectorName = trim((string) GETPOST('zetik_connector_name', 'alphanohtml', 2));
    if ($connectorName === '') {
        $connectorName = 'dolibarr';
    }

    try {
        $decoded = ZetikPairing::decode($pairingKey);
        $paired = ZetikEdgeClient::pair($pairingKey, $connectorName);

        $edgeUrl = (string) ($paired['edge_url'] ?? $decoded->edgeUrl);
        $nodeId = (string) ($paired['node_id'] ?? $decoded->nodeId);
        $relayUrl = (string) ($paired['relay_url'] ?? ($decoded->relayUrl ?? ''));
        $apiKey = (string) ($paired['api_key'] ?? '');
        $webhookSecret = (string) ($paired['webhook_secret'] ?? '');
        $mode = $relayUrl !== '' ? 'cloud_relay' : 'lan';

        dolibarr_set_const($db, 'ZETIK_EDGE_URL', $edgeUrl, 'chaine', 0, '', $conf->entity);
        dolibarr_set_const($db, 'ZETIK_NODE_ID', $nodeId, 'chaine', 0, '', $conf->entity);
        dolibarr_set_const($db, 'ZETIK_RELAY_URL', $relayUrl, 'chaine', 0, '', $conf->entity);
        dolibarr_set_const($db, 'ZETIK_CONNECTION_MODE', $mode, 'chaine', 0, '', $conf->entity);
        if ($apiKey !== '') {
            dolibarr_set_const($db, 'ZETIK_API_KEY', $apiKey, 'chaine', 0, '', $conf->entity);
        }
        if ($webhookSecret !== '') {
            dolibarr_set_const($db, 'ZETIK_WEBHOOK_SECRET', $webhookSecret, 'chaine', 0, '', $conf->entity);
        }

        setEventMessages($langs->trans('ZetikPairingSuccess'), null, 'mesgs');
    } catch (Throwable $err) {
        setEventMessages($err->getMessage(), null, 'errors');
    }
} elseif ($action === 'save_config') {
    $edgeUrl = trim((string) GETPOST('zetik_edge_url', 'alphanohtml', 2));
    $connectionMode = trim((string) GETPOST('zetik_connection_mode', 'aZ09', 2));
    if (!in_array($connectionMode, ['lan', 'cloud_relay'], true)) {
        $connectionMode = 'lan';
    }
    $nodeId = trim((string) GETPOST('zetik_node_id', 'alphanohtml', 2));
    $relayUrl = trim((string) GETPOST('zetik_relay_url', 'alphanohtml', 2));
    $defaultPoolId = trim((string) GETPOST('zetik_default_pool_id', 'alphanohtml', 2));
    $defaultFormat = trim((string) GETPOST('zetik_default_format', 'aZ09', 2));
    if ($defaultFormat === '') {
        $defaultFormat = 'ZPL2';
    }
    $verifyTls = GETPOST('zetik_verify_tls', 'int', 2) ? '1' : '0';
    $mappingsJson = trim((string) GETPOST('zetik_event_mappings_json', 'restricthtml', 2));

    if ($mappingsJson !== '') {
        try {
            json_decode($mappingsJson, true, 16, JSON_THROW_ON_ERROR);
        } catch (JsonException $err) {
            setEventMessages('Invalid event mappings JSON: ' . $err->getMessage(), null, 'errors');
            $mappingsJson = (string) ($conf->global->ZETIK_EVENT_MAPPINGS_JSON ?? '');
        }
    }

    dolibarr_set_const($db, 'ZETIK_EDGE_URL', $edgeUrl, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_CONNECTION_MODE', $connectionMode, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_NODE_ID', $nodeId, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_RELAY_URL', $relayUrl, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_DEFAULT_POOL_ID', $defaultPoolId, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_DEFAULT_FORMAT', $defaultFormat, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_VERIFY_TLS', $verifyTls, 'chaine', 0, '', $conf->entity);
    dolibarr_set_const($db, 'ZETIK_EVENT_MAPPINGS_JSON', $mappingsJson, 'chaine', 0, '', $conf->entity);

    setEventMessages($langs->trans('SetupSaved'), null, 'mesgs');
} elseif ($action === 'test_connection') {
    $cfg = ZetikConfig::fromDolibarrConf($conf);
    if (!$cfg->isConfigured()) {
        setEventMessages($langs->trans('ZetikNotConfigured'), null, 'errors');
    } else {
        try {
            $client = new ZetikEdgeClient(
                baseUrl: $cfg->edgeUrl,
                apiKey: $cfg->apiKey,
                connectionMode: $cfg->connectionMode,
                nodeId: $cfg->nodeId,
                relayUrl: $cfg->relayUrl,
                timeoutSeconds: $cfg->timeoutSeconds,
                verifyTls: $cfg->verifyTls
            );
            $health = $client->healthz();
            $status = is_string($health['status'] ?? null) ? $health['status'] : 'ok';
            setEventMessages($langs->trans('ZetikConnectionOk') . ' (' . $status . ')', null, 'mesgs');
        } catch (Throwable $err) {
            setEventMessages($err->getMessage(), null, 'errors');
        }
    }
}

$cfg = ZetikConfig::fromDolibarrConf($conf);
$currentMappingsJson = (string) ($conf->global->ZETIK_EVENT_MAPPINGS_JSON ?? '');
if ($currentMappingsJson === '') {
    $defaultRules = [];
    foreach (ZetikPayloadMapper::SUPPORTED_EVENTS as $ev) {
        $defaultRules[$ev] = [
            'enabled' => false,
            'pool_id' => $cfg->defaultPoolId,
            'template_commit_id' => '',
            'quantity' => 1,
            'field_map' => new stdClass(),
        ];
    }
    $currentMappingsJson = (string) json_encode($defaultRules, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES);
}

$selfUrl = htmlspecialchars((string) $_SERVER['PHP_SELF'], ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
$csrfToken = htmlspecialchars((string) newToken(), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');

llxHeader('', $langs->trans('ZetikPrintSetup'));
print load_fiche_titre($langs->trans('ZetikPrintSetup'), '', 'fa-print');

foreach (ZetikOldInstall::directories(dirname(__DIR__), DOL_DOCUMENT_ROOT) as $oldDirectory) {
    $warning = $langs->transnoentitiesnoconv('ZetikOldInstallFound', $oldDirectory);
    print '<div class="warning">' . htmlspecialchars($warning, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</div>';
}

print '<h3>' . htmlspecialchars($langs->trans('ZetikOneClickPairing'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</h3>';
print '<form method="POST" action="' . $selfUrl . '">';
print '<input type="hidden" name="token" value="' . $csrfToken . '">';
print '<input type="hidden" name="action" value="pair">';
print '<table class="noborder centpercent">';
print '<tr class="oddeven"><td class="titlefield">' . htmlspecialchars($langs->trans('ZetikPairingKey'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</td>';
print '<td><input type="text" name="zetik_pairing_key" class="minwidth500" placeholder="ztk_pair_..." required></td></tr>';
print '<tr class="oddeven"><td>' . htmlspecialchars($langs->trans('ZetikConnectorName'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</td>';
print '<td><input type="text" name="zetik_connector_name" class="minwidth300" value="dolibarr"></td></tr>';
print '</table>';
print '<div class="tabsAction"><input type="submit" class="button" value="' . htmlspecialchars($langs->trans('ZetikPairButton'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></div>';
print '</form>';

print '<h3>' . htmlspecialchars($langs->trans('ZetikConnectorSettings'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</h3>';
print '<form method="POST" action="' . $selfUrl . '">';
print '<input type="hidden" name="token" value="' . $csrfToken . '">';
print '<input type="hidden" name="action" value="save_config">';
print '<table class="noborder centpercent">';
print '<tr class="oddeven"><td class="titlefield">Edge URL</td><td><input type="text" name="zetik_edge_url" class="minwidth400" value="' . htmlspecialchars($cfg->edgeUrl, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></td></tr>';
print '<tr class="oddeven"><td>Connection Mode</td><td><select name="zetik_connection_mode"><option value="lan"' . ($cfg->connectionMode === 'lan' ? ' selected' : '') . '>LAN</option><option value="cloud_relay"' . ($cfg->connectionMode === 'cloud_relay' ? ' selected' : '') . '>Cloud Relay</option></select></td></tr>';
print '<tr class="oddeven"><td>Node ID</td><td><input type="text" name="zetik_node_id" class="minwidth300" value="' . htmlspecialchars((string) ($cfg->nodeId ?? ''), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></td></tr>';
print '<tr class="oddeven"><td>Relay URL</td><td><input type="text" name="zetik_relay_url" class="minwidth400" value="' . htmlspecialchars((string) ($cfg->relayUrl ?? ''), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></td></tr>';
print '<tr class="oddeven"><td>Default Printer Pool ID</td><td><input type="text" name="zetik_default_pool_id" class="minwidth300" value="' . htmlspecialchars($cfg->defaultPoolId, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></td></tr>';
print '<tr class="oddeven"><td>Default Format</td><td><input type="text" name="zetik_default_format" class="minwidth150" value="' . htmlspecialchars($cfg->defaultFormat, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></td></tr>';
print '<tr class="oddeven"><td>Verify TLS</td><td><input type="checkbox" name="zetik_verify_tls" value="1"' . ($cfg->verifyTls ? ' checked' : '') . '></td></tr>';
print '<tr class="oddeven"><td>Event Mappings JSON</td><td><textarea name="zetik_event_mappings_json" rows="12" class="centpercent">' . htmlspecialchars($currentMappingsJson, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '</textarea></td></tr>';
print '</table>';
print '<div class="tabsAction"><input type="submit" class="button" value="' . htmlspecialchars($langs->trans('Save'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></div>';
print '</form>';

print '<form method="POST" action="' . $selfUrl . '">';
print '<input type="hidden" name="token" value="' . $csrfToken . '">';
print '<input type="hidden" name="action" value="test_connection">';
print '<div class="tabsAction"><input type="submit" class="butAction" value="' . htmlspecialchars($langs->trans('ZetikTestConnection'), ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8') . '"></div>';
print '</form>';

llxFooter();
$db->close();
