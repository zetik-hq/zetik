<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Offline pure-PHP test suite for addons/dolibarr_zetik_print.
 */

declare(strict_types=1);

$addonRoot = dirname(__DIR__);

require_once __DIR__ . '/TestRunner.php';
require_once __DIR__ . '/stubs/DolibarrModules.php';
require_once __DIR__ . '/stubs/DolibarrTriggers.php';

require_once $addonRoot . '/class/ZetikAdminGuard.php';
require_once $addonRoot . '/class/ZetikPairing.php';
require_once $addonRoot . '/class/ZetikIdempotency.php';
require_once $addonRoot . '/class/ZetikHttpTransport.php';
require_once $addonRoot . '/class/ZetikEdgeClient.php';
require_once $addonRoot . '/class/ZetikConfig.php';
require_once $addonRoot . '/class/ZetikPayloadMapper.php';
require_once $addonRoot . '/core/modules/modZetikPrint.class.php';
require_once $addonRoot . '/core/triggers/interface_99_modZetikPrint_ZetikPrintTriggers.class.php';
require_once $addonRoot . '/class/actions_zetikprint.class.php';

final class FakeHttpTransport implements ZetikHttpTransportInterface
{
    /** @var array<int, array{method: string, url: string, headers: array<string, string>, body: ?string}> */
    public array $requests = [];
    /** @var array<int, ZetikHttpResponse|Throwable> */
    private array $queue;

    /**
     * @param array<int, ZetikHttpResponse|Throwable> $responses
     */
    public function __construct(array $responses = [])
    {
        $this->queue = $responses;
    }

    public function request(
        string $method,
        string $url,
        array $headers = [],
        ?string $body = null,
        float $timeoutSeconds = 15.0,
        bool $verifyTls = true
    ): ZetikHttpResponse {
        $this->requests[] = [
            'method' => $method,
            'url' => $url,
            'headers' => $headers,
            'body' => $body,
        ];
        if (empty($this->queue)) {
            throw new RuntimeException('FakeHttpTransport queue exhausted');
        }
        $next = array_shift($this->queue);
        if ($next instanceof Throwable) {
            throw $next;
        }
        return $next;
    }
}

/**
 * Helper to build a synthetic `ztk_pair_<base64url>` pairing key for tests.
 *
 * @param array<string, mixed> $payload
 */
function makePairingKey(array $payload): string
{
    $json = json_encode($payload, JSON_THROW_ON_ERROR);
    $b64 = rtrim(strtr(base64_encode($json), '+/', '-_'), '=');
    return 'ztk_pair_' . $b64;
}

$runner = new ZetikTestRunner();

// --- Slice 1: Pairing Key Decoder & Deterministic Idempotency Key ---

$runner->test('pairing: decodes LAN pairing key and redacts token in debug info', function (): void {
    $raw = makePairingKey([
        'node_id' => 'edge-plant-01',
        'edge_url' => 'http://192.168.10.25:8080/',
        'token' => 'secret_pair_tok_12345',
    ]);
    $payload = ZetikPairing::decode($raw);

    ZetikTestRunner::assertSame('edge-plant-01', $payload->nodeId);
    ZetikTestRunner::assertSame('http://192.168.10.25:8080', $payload->edgeUrl);
    ZetikTestRunner::assertSame('secret_pair_tok_12345', $payload->token);
    ZetikTestRunner::assertSame(null, $payload->relayUrl);
    ZetikTestRunner::assertSame('lan', $payload->connectionMode());

    $debug = print_r($payload, true);
    ZetikTestRunner::assertNotContains('secret_pair_tok_12345', $debug);
    ZetikTestRunner::assertContains('[REDACTED]', $debug);
});

$runner->test('pairing: decodes cloud_relay pairing key', function (): void {
    $raw = makePairingKey([
        'node_id' => 'edge-cloud-02',
        'edge_url' => 'http://127.0.0.1:8080',
        'relay_url' => 'https://relay.zetik.example/',
        'token' => 'tok_relay_abc',
    ]);
    $payload = ZetikPairing::decode($raw);

    ZetikTestRunner::assertSame('cloud_relay', $payload->connectionMode());
    ZetikTestRunner::assertSame('https://relay.zetik.example', $payload->relayUrl);
});

$runner->test('pairing: rejects malformed prefix, invalid base64, and non-http scheme', function (): void {
    ZetikTestRunner::assertThrows(
        ZetikPairingException::class,
        fn () => ZetikPairing::decode('invalid_key'),
        'ztk_pair_'
    );
    ZetikTestRunner::assertThrows(
        ZetikPairingException::class,
        fn () => ZetikPairing::decode('ztk_pair_!!!notbase64!!!')
    );
    $badUrl = makePairingKey([
        'node_id' => 'edge-1',
        'edge_url' => 'ftp://192.168.1.5',
        'token' => 'tok',
    ]);
    ZetikTestRunner::assertThrows(
        ZetikPairingException::class,
        fn () => ZetikPairing::decode($badUrl),
        'http(s)'
    );
});

$runner->test('idempotency: builds deterministic initial and reprint keys', function (): void {
    $k1 = ZetikIdempotency::buildInitialKey(1, 'SHIPPING_VALIDATE', 'shipping', 42, 1);
    $k2 = ZetikIdempotency::buildInitialKey(1, 'SHIPPING_VALIDATE', 'shipping', 42, 1);
    ZetikTestRunner::assertSame('dolibarr:1:SHIPPING_VALIDATE:shipping:42:v1', $k1);
    ZetikTestRunner::assertSame($k1, $k2);

    $reprint = ZetikIdempotency::buildReprintKey(2, 'commande', 99, 3);
    ZetikTestRunner::assertSame('dolibarr:2:commande:99:reprint:3', $reprint);
});

$runner->test('idempotency: rejects invalid segments and non-positive IDs', function (): void {
    ZetikTestRunner::assertThrows(
        InvalidArgumentException::class,
        fn () => ZetikIdempotency::buildInitialKey(0, 'SHIPPING_VALIDATE', 'shipping', 1)
    );
    ZetikTestRunner::assertThrows(
        InvalidArgumentException::class,
        fn () => ZetikIdempotency::buildInitialKey(1, 'BAD:EVENT', 'shipping', 1)
    );
    ZetikTestRunner::assertThrows(
        InvalidArgumentException::class,
        fn () => ZetikIdempotency::buildReprintKey(1, 'shipping', 0, 1)
    );
});

// --- Slice 2: ZetikEdgeClient (1-Click Pairing, Print Dispatch & Error Handling) ---

$runner->test('client: 1-click pair exchanges pairing key via POST /api/v1/auth/pair', function (): void {
    $raw = makePairingKey([
        'node_id' => 'edge-dock-01',
        'edge_url' => 'http://10.20.30.40:8080',
        'token' => 'pair_tok_once',
    ]);
    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(200, json_encode([
            'node_id' => 'edge-dock-01',
            'edge_url' => 'http://10.20.30.40:8080',
            'api_key' => 'ztk_live_secret_999',
            'api_key_id' => 'key_01',
            'scope' => 'connector',
            'webhook_secret' => 'whsec_test_123',
        ], JSON_THROW_ON_ERROR)),
    ]);

    $resp = ZetikEdgeClient::pair($raw, 'dolibarr-plant-a', $transport);
    ZetikTestRunner::assertSame('edge-dock-01', $resp['node_id']);
    ZetikTestRunner::assertSame('ztk_live_secret_999', $resp['api_key']);
    ZetikTestRunner::assertSame(1, count($transport->requests));
    ZetikTestRunner::assertSame('POST', $transport->requests[0]['method']);
    ZetikTestRunner::assertSame('http://10.20.30.40:8080/api/v1/auth/pair', $transport->requests[0]['url']);
    $sentBody = json_decode((string) $transport->requests[0]['body'], true, 16, JSON_THROW_ON_ERROR);
    ZetikTestRunner::assertSame($raw, $sentBody['pairing_key']);
    ZetikTestRunner::assertSame('dolibarr-plant-a', $sentBody['connector_name']);
});

$runner->test('client: printSingle sends Bearer auth, Idempotency-Key header, and cloud_relay prefix', function (): void {
    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(202, json_encode([
            'job_id' => 'job_01TEST',
            'status' => 'queued',
        ], JSON_THROW_ON_ERROR)),
    ]);
    $client = new ZetikEdgeClient(
        baseUrl: 'http://127.0.0.1:8080',
        apiKey: 'ztk_secret_bearer_abc',
        connectionMode: 'cloud_relay',
        nodeId: 'edge-node-7',
        relayUrl: 'https://relay.zetik.example',
        transport: $transport
    );

    $debug = print_r($client, true);
    ZetikTestRunner::assertNotContains('ztk_secret_bearer_abc', $debug);
    ZetikTestRunner::assertContains('[REDACTED]', $debug);

    $res = $client->printSingle(
        poolId: 'pool-dock-a',
        idempotencyKey: 'dolibarr:1:SHIPPING_VALIDATE:shipping:42:v1',
        variables: ['shipment_ref' => 'SH2601-0001', 'customer' => 'Acme Corp'],
        templateCommitId: 'sha512:abcdef',
        quantity: 2
    );

    ZetikTestRunner::assertSame('job_01TEST', $res['job_id']);
    ZetikTestRunner::assertSame(
        'https://relay.zetik.example/nodes/edge-node-7/api/v1/print',
        $transport->requests[0]['url']
    );
    ZetikTestRunner::assertSame(
        'Bearer ztk_secret_bearer_abc',
        $transport->requests[0]['headers']['Authorization'] ?? ''
    );
    ZetikTestRunner::assertSame(
        'dolibarr:1:SHIPPING_VALIDATE:shipping:42:v1',
        $transport->requests[0]['headers']['Idempotency-Key'] ?? ''
    );
    $body = json_decode((string) $transport->requests[0]['body'], true, 16, JSON_THROW_ON_ERROR);
    ZetikTestRunner::assertSame('pool-dock-a', $body['pool_id']);
    ZetikTestRunner::assertSame('sha512:abcdef', $body['template_commit_id']);
    ZetikTestRunner::assertSame(2, $body['quantity']);
});

$runner->test('client: maps 401/403 to ZetikAuthException, 5xx to ZetikApiException, and transport failures to ZetikTransportException', function (): void {
    $authClient = new ZetikEdgeClient(
        baseUrl: 'http://127.0.0.1:8080',
        apiKey: 'bad_key',
        transport: new FakeHttpTransport([
            new ZetikHttpResponse(401, '{"error":"invalid api key"}'),
        ])
    );
    ZetikTestRunner::assertThrows(
        ZetikAuthException::class,
        fn () => $authClient->healthz(),
        'invalid api key'
    );

    $apiClient = new ZetikEdgeClient(
        baseUrl: 'http://127.0.0.1:8080',
        apiKey: 'ok_key',
        transport: new FakeHttpTransport([
            new ZetikHttpResponse(503, '{"error":"printer pool offline"}'),
        ])
    );
    ZetikTestRunner::assertThrows(
        ZetikApiException::class,
        fn () => $apiClient->printSingle('pool-1', 'dolibarr:1:ORDER_VALIDATE:commande:5:v1', []),
        'printer pool offline'
    );

    $downClient = new ZetikEdgeClient(
        baseUrl: 'http://127.0.0.1:8080',
        apiKey: 'ok_key',
        transport: new FakeHttpTransport([
            new ZetikTransportException('connection refused'),
        ])
    );
    ZetikTestRunner::assertThrows(
        ZetikTransportException::class,
        fn () => $downClient->healthz(),
        'connection refused'
    );
});

// --- Slice 3: ZetikConfig & ZetikPayloadMapper ---

$runner->test('config: loads Dolibarr conf->global values, parses event mappings, and redacts API key', function (): void {
    $conf = new stdClass();
    $conf->global = new stdClass();
    $conf->global->ZETIK_EDGE_URL = 'http://192.168.1.50:8080';
    $conf->global->ZETIK_API_KEY = 'ztk_super_secret_key';
    $conf->global->ZETIK_CONNECTION_MODE = 'lan';
    $conf->global->ZETIK_NODE_ID = 'edge-plant-1';
    $conf->global->ZETIK_DEFAULT_POOL_ID = 'pool-shipping';
    $conf->global->ZETIK_EVENT_MAPPINGS_JSON = json_encode([
        'SHIPPING_VALIDATE' => [
            'enabled' => true,
            'pool_id' => 'pool-dock-1',
            'template_commit_id' => 'sha512:ship01',
            'quantity' => 2,
            'field_map' => ['customer_name' => 'thirdparty.name'],
        ],
    ], JSON_THROW_ON_ERROR);

    $cfg = ZetikConfig::fromDolibarrConf($conf);
    ZetikTestRunner::assertTrue($cfg->isConfigured());
    ZetikTestRunner::assertSame('http://192.168.1.50:8080', $cfg->edgeUrl);
    ZetikTestRunner::assertSame('pool-shipping', $cfg->defaultPoolId);

    $rule = $cfg->ruleForEvent('SHIPPING_VALIDATE');
    ZetikTestRunner::assertTrue($rule !== null);
    ZetikTestRunner::assertTrue($rule->enabled);
    ZetikTestRunner::assertSame('pool-dock-1', $rule->poolId);
    ZetikTestRunner::assertSame('sha512:ship01', $rule->templateCommitId);
    ZetikTestRunner::assertSame(2, $rule->quantity);
    ZetikTestRunner::assertSame(['customer_name' => 'thirdparty.name'], $rule->fieldMap);

    $debug = print_r($cfg, true);
    ZetikTestRunner::assertNotContains('ztk_super_secret_key', $debug);
    ZetikTestRunner::assertContains('[REDACTED]', $debug);
});

$runner->test('mapper: supports the 5 verified Dolibarr events and explicitly excludes MO_PRODUCE', function (): void {
    foreach (['SHIPPING_VALIDATE', 'ORDER_VALIDATE', 'PRODUCT_MODIFY', 'STOCK_MOVEMENT', 'MO_MODIFY'] as $ev) {
        ZetikTestRunner::assertTrue(ZetikPayloadMapper::isSupportedEvent($ev), "Expected $ev to be supported");
    }
    ZetikTestRunner::assertFalse(ZetikPayloadMapper::isSupportedEvent('MO_PRODUCE'), 'MO_PRODUCE must not be supported');
    ZetikTestRunner::assertFalse(ZetikPayloadMapper::isSupportedEvent('UNKNOWN_EVENT'));
});

$runner->test('mapper: builds payloads for all 5 events and applies dot-path field_map overrides', function (): void {
    $shipment = (object) [
        'id' => 101,
        'entity' => 1,
        'ref' => 'SH2601-0101',
        'tracking_number' => '1Z999AA10123456784',
        'weight' => '12.5',
        'thirdparty' => (object) ['name' => 'Acme Logistics'],
        'lines' => [(object) ['qty' => 4], (object) ['qty' => 2]],
    ];
    $vars = ZetikPayloadMapper::buildVariables('SHIPPING_VALIDATE', $shipment, ['carrier_ref' => 'tracking_number', 'client' => 'thirdparty.name']);
    ZetikTestRunner::assertSame('SHIPPING_VALIDATE', $vars['event']);
    ZetikTestRunner::assertSame('SH2601-0101', $vars['ref']);
    ZetikTestRunner::assertSame('1Z999AA10123456784', $vars['tracking_number']);
    ZetikTestRunner::assertSame('Acme Logistics', $vars['thirdparty_name']);
    ZetikTestRunner::assertSame(2, $vars['lines_count']);
    ZetikTestRunner::assertSame('1Z999AA10123456784', $vars['carrier_ref']);
    ZetikTestRunner::assertSame('Acme Logistics', $vars['client']);

    $mo = (object) [
        'id' => 55,
        'entity' => 1,
        'ref' => 'MO2601-0055',
        'label' => 'Batch Alpha',
        'qty' => 50,
        'product_ref' => 'SKU-900',
        'status' => 2,
    ];
    $moVars = ZetikPayloadMapper::buildVariables('MO_MODIFY', $mo);
    ZetikTestRunner::assertSame('MO_MODIFY', $moVars['event']);
    ZetikTestRunner::assertSame('MO2601-0055', $moVars['ref']);
    ZetikTestRunner::assertSame('SKU-900', $moVars['product_ref']);
    ZetikTestRunner::assertSame('50', (string) $moVars['qty']);

    $stock = (object) [
        'id' => 88,
        'entity' => 1,
        'product_id' => 12,
        'product_ref' => 'SKU-900',
        'warehouse_id' => 3,
        'qty' => 10,
        'batch' => 'LOT-2026-A',
        'label' => 'Receipt dock 1',
    ];
    $stockVars = ZetikPayloadMapper::buildVariables('STOCK_MOVEMENT', $stock);
    ZetikTestRunner::assertSame('LOT-2026-A', $stockVars['batch']);
    ZetikTestRunner::assertSame('SKU-900', $stockVars['product_ref']);
});

// --- Slice 4: modZetikPrint Descriptor, Triggers & addMoreActionsButtons Hooks ---

$runner->test('descriptor: modZetikPrint declares GPL-3.0-or-later, triggers, hooks, and setup page', function (): void {
    $mod = new modZetikPrint(null);
    ZetikTestRunner::assertSame('ZetikPrint', $mod->name);
    ZetikTestRunner::assertSame('GPL-3.0-or-later', $mod->license);
    ZetikTestRunner::assertSame(1, $mod->module_parts['triggers'] ?? 0);
    $hooks = $mod->module_parts['hooks'] ?? [];
    ZetikTestRunner::assertTrue(is_array($hooks));
    foreach (['expeditioncard', 'ordercard', 'productcard', 'mocard'] as $ctx) {
        ZetikTestRunner::assertTrue(in_array($ctx, $hooks, true), "Missing hook context: $ctx");
    }
    ZetikTestRunner::assertTrue(in_array('setup.php@dolibarr_zetik_print', $mod->config_page_url, true));
});

$runner->test('triggers: dispatches verified events with deterministic Idempotency-Key and ignores MO_PRODUCE', function (): void {
    $conf = new stdClass();
    $conf->global = new stdClass();
    $conf->global->ZETIK_EDGE_URL = 'http://192.168.10.25:8080';
    $conf->global->ZETIK_API_KEY = 'ztk_trigger_key_01';
    $conf->global->ZETIK_DEFAULT_POOL_ID = 'pool-main';
    $conf->global->ZETIK_EVENT_MAPPINGS_JSON = json_encode([
        'SHIPPING_VALIDATE' => ['enabled' => true, 'pool_id' => 'pool-ship', 'template_commit_id' => 'sha512:ship'],
        'ORDER_VALIDATE' => ['enabled' => true, 'pool_id' => 'pool-ord', 'template_commit_id' => 'sha512:ord'],
        'PRODUCT_MODIFY' => ['enabled' => true, 'pool_id' => 'pool-prod', 'template_commit_id' => 'sha512:prod'],
        'STOCK_MOVEMENT' => ['enabled' => true, 'pool_id' => 'pool-stk', 'template_commit_id' => 'sha512:stk'],
        'MO_MODIFY' => ['enabled' => true, 'pool_id' => 'pool-mo', 'template_commit_id' => 'sha512:mo'],
        'MO_PRODUCE' => ['enabled' => true, 'pool_id' => 'pool-mo', 'template_commit_id' => 'sha512:mo'],
    ], JSON_THROW_ON_ERROR);

    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(202, '{"job_id":"job_1"}'),
        new ZetikHttpResponse(202, '{"job_id":"job_2"}'),
        new ZetikHttpResponse(202, '{"job_id":"job_3"}'),
        new ZetikHttpResponse(202, '{"job_id":"job_4"}'),
        new ZetikHttpResponse(202, '{"job_id":"job_5"}'),
    ]);
    $trigger = new InterfaceZetikPrintTriggers(null, $transport);

    $events = [
        ['SHIPPING_VALIDATE', (object) ['id' => 11, 'entity' => 1, 'ref' => 'SH-11'], 'dolibarr:1:SHIPPING_VALIDATE:shipping:11:v1'],
        ['ORDER_VALIDATE', (object) ['id' => 22, 'entity' => 1, 'ref' => 'SO-22'], 'dolibarr:1:ORDER_VALIDATE:commande:22:v1'],
        ['PRODUCT_MODIFY', (object) ['id' => 33, 'entity' => 1, 'ref' => 'PRD-33'], 'dolibarr:1:PRODUCT_MODIFY:product:33:v1'],
        ['STOCK_MOVEMENT', (object) ['id' => 44, 'entity' => 1, 'product_ref' => 'PRD-33', 'batch' => 'B1'], 'dolibarr:1:STOCK_MOVEMENT:stock_movement:44:v1'],
        ['MO_MODIFY', (object) ['id' => 55, 'entity' => 1, 'ref' => 'MO-55'], 'dolibarr:1:MO_MODIFY:mo:55:v1'],
    ];

    foreach ($events as $idx => [$evName, $obj, $expectedKey]) {
        $rc = $trigger->runTrigger($evName, $obj, null, null, $conf);
        ZetikTestRunner::assertSame(1, $rc, "Trigger $evName should return 1 on success");
        ZetikTestRunner::assertSame($expectedKey, $transport->requests[$idx]['headers']['Idempotency-Key'] ?? '');
    }

    // Explicitly verify MO_PRODUCE is ignored even if present in config JSON
    $rcIgnored = $trigger->runTrigger('MO_PRODUCE', (object) ['id' => 66, 'entity' => 1, 'ref' => 'MO-66'], null, null, $conf);
    ZetikTestRunner::assertSame(0, $rcIgnored, 'MO_PRODUCE must be ignored and return 0');
    ZetikTestRunner::assertSame(5, count($transport->requests));
});

$runner->test('triggers: records error and returns -1 on failed Zetik Edge REST dispatch', function (): void {
    $conf = new stdClass();
    $conf->global = new stdClass();
    $conf->global->ZETIK_EDGE_URL = 'http://192.168.10.25:8080';
    $conf->global->ZETIK_API_KEY = 'ztk_trigger_key_01';
    $conf->global->ZETIK_EVENT_MAPPINGS_JSON = json_encode([
        'SHIPPING_VALIDATE' => ['enabled' => true, 'pool_id' => 'pool-ship'],
    ], JSON_THROW_ON_ERROR);

    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(502, '{"error":"edge printer unreachable"}'),
    ]);
    $trigger = new InterfaceZetikPrintTriggers(null, $transport);

    $rc = $trigger->runTrigger('SHIPPING_VALIDATE', (object) ['id' => 77, 'entity' => 1, 'ref' => 'SH-77'], null, null, $conf);
    ZetikTestRunner::assertSame(-1, $rc);
    ZetikTestRunner::assertContains('edge printer unreachable', $trigger->error);
    ZetikTestRunner::assertSame(1, count($trigger->errors));
});

$runner->test('hooks: addMoreActionsButtons renders escaped Print Label button on supported cards only', function (): void {
    $conf = new stdClass();
    $conf->global = new stdClass();
    $conf->global->ZETIK_EDGE_URL = 'http://192.168.10.25:8080';
    $conf->global->ZETIK_API_KEY = 'ztk_hook_key_01';

    $hook = new ActionsZetikPrint(null);
    $obj = (object) ['id' => 42, 'ref' => 'SH<script>alert(1)</script>'];
    $action = '';

    foreach (['expeditioncard:globalcard', 'ordercard:globalcard', 'productcard', 'mocard'] as $ctx) {
        $hook->resprints = '';
        $rc = $hook->addMoreActionsButtons(['context' => $ctx], $obj, $action, null, $conf);
        ZetikTestRunner::assertSame(0, $rc);
        ZetikTestRunner::assertContains('butAction', $hook->resprints, "Expected button on context $ctx");
        ZetikTestRunner::assertContains('zetik_print_label', $hook->resprints);
        ZetikTestRunner::assertContains('id=42', $hook->resprints);
        ZetikTestRunner::assertNotContains('<script>', $hook->resprints, 'Must escape XSS in rendered output');
    }

    // Unrelated context renders nothing
    $hook->resprints = '';
    $hook->addMoreActionsButtons(['context' => 'invoicecard:globalcard'], $obj, $action, null, $conf);
    ZetikTestRunner::assertSame('', $hook->resprints);
});

// --- Slice 5: Security & Bounded Input (POST + CSRF Guard, MAX_RESPONSE_BYTES Cap) ---

$runner->test('security: admin guard rejects GET and invalid/missing CSRF tokens, accepts valid POST + CSRF', function () use ($addonRoot): void {
    foreach (['pair', 'save_config', 'test_connection'] as $mutating) {
        ZetikTestRunner::assertTrue(ZetikAdminGuard::isMutatingAction($mutating));
    }
    ZetikTestRunner::assertFalse(ZetikAdminGuard::isMutatingAction('view'));

    ZetikTestRunner::assertThrows(
        ZetikCsrfException::class,
        fn () => ZetikAdminGuard::verifyPostAndCsrf('GET', 'tok_123', 'tok_123'),
        'HTTP POST'
    );
    ZetikTestRunner::assertThrows(
        ZetikCsrfException::class,
        fn () => ZetikAdminGuard::verifyPostAndCsrf('POST', '', 'tok_123'),
        'CSRF token'
    );
    ZetikTestRunner::assertThrows(
        ZetikCsrfException::class,
        fn () => ZetikAdminGuard::verifyPostAndCsrf('POST', 'wrong_tok', 'tok_123'),
        'CSRF token'
    );
    ZetikTestRunner::assertThrows(
        ZetikCsrfException::class,
        fn () => ZetikAdminGuard::verifyPostAndCsrf('POST', 'tok_123', ''),
        'CSRF token'
    );

    // Valid POST + matching session token succeeds without throwing
    ZetikAdminGuard::verifyPostAndCsrf('POST', 'tok_valid_abc', 'tok_valid_abc');

    // Confirm admin/setup.php wires ZetikAdminGuard::verifyPostAndCsrf
    $setupSrc = (string) file_get_contents($addonRoot . '/admin/setup.php');
    ZetikTestRunner::assertContains('ZetikAdminGuard::verifyPostAndCsrf(', $setupSrc);
});

$runner->test('transport: ZetikNativeHttpTransport accepts MAX_RESPONSE_BYTES and rejects MAX_RESPONSE_BYTES + 1', function (): void {
    $limit = ZetikNativeHttpTransport::MAX_RESPONSE_BYTES;
    $serverScript = <<<'PHP'
$server = stream_socket_server('tcp://127.0.0.1:0', $errno, $errstr);
if ($server === false) { exit(2); }
$name = stream_socket_get_name($server, false);
echo $name . "\n";
flush();
for ($i = 0; $i < 2; $i++) {
    $conn = @stream_socket_accept($server, 5);
    if ($conn === false) { break; }
    $req = '';
    while (!str_contains($req, "\r\n\r\n") && !feof($conn)) {
        $chunk = fread($conn, 4096);
        if ($chunk === false || $chunk === '') { break; }
        $req .= $chunk;
    }
    $isOver = str_contains($req, 'GET /over ');
    $size = $isOver ? ((int) $argv[1] + 1) : (int) $argv[1];
    $body = str_repeat('A', $size);
    $resp = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {$size}\r\nConnection: close\r\n\r\n{$body}";
    $written = 0;
    $total = strlen($resp);
    while ($written < $total) {
        $n = @fwrite($conn, substr($resp, $written));
        if ($n === false || $n === 0) { break; }
        $written += $n;
    }
    fclose($conn);
}
fclose($server);
PHP;

    $descriptors = [
        0 => ['pipe', 'r'],
        1 => ['pipe', 'w'],
        2 => ['pipe', 'w'],
    ];
    $proc = proc_open([PHP_BINARY, '-r', $serverScript, '--', (string) $limit], $descriptors, $pipes);
    ZetikTestRunner::assertTrue(is_resource($proc), 'Failed to start local loopback test HTTP server');

    try {
        $addr = trim((string) fgets($pipes[1]));
        ZetikTestRunner::assertContains('127.0.0.1:', $addr, 'Expected bound loopback address');

        $transport = new ZetikNativeHttpTransport();

        // Exact limit (MAX_RESPONSE_BYTES) must succeed
        $okResp = $transport->request('GET', "http://{$addr}/exact", ['Accept' => 'text/plain'], null, 5.0, false);
        ZetikTestRunner::assertSame(200, $okResp->statusCode);
        ZetikTestRunner::assertSame($limit, strlen($okResp->body));

        // One byte over limit (MAX_RESPONSE_BYTES + 1) must be rejected
        ZetikTestRunner::assertThrows(
            RuntimeException::class,
            fn () => $transport->request('GET', "http://{$addr}/over", ['Accept' => 'text/plain'], null, 5.0, false),
            'exceeded maximum allowed size'
        );
    } finally {
        foreach ($pipes as $p) {
            if (is_resource($p)) {
                fclose($p);
            }
        }
        proc_close($proc);
    }
});

exit($runner->run());
