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
require_once $addonRoot . '/class/ZetikOldInstall.php';
require_once $addonRoot . '/class/ZetikPayloadMapper.php';
require_once $addonRoot . '/core/modules/modZetikPrint.class.php';
require_once $addonRoot . '/core/triggers/interface_99_modZetikPrint_ZetikPrintTriggers.class.php';
require_once $addonRoot . '/class/actions_zetikprint.class.php';

final class FakeHttpTransport implements ZetikHttpTransportInterface
{
    /** @var array<int, array{method: string, url: string, headers: array<string, string>, body: ?string, timeoutSeconds: float}> */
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
            'timeoutSeconds' => $timeoutSeconds,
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
    // printf '{"quantity":1}' | sha256sum | cut -c1-32
    ZetikTestRunner::assertSame(
        'dolibarr:1:SHIPPING_VALIDATE:shipping:42:60fc81f16fa90167afeffcf8bf4f20a7',
        ZetikIdempotency::buildInitialKey(1, 'SHIPPING_VALIDATE', 'shipping', 42, ['quantity' => 1])
    );

    $reprint = ZetikIdempotency::buildReprintKey(2, 'commande', 99, 3);
    ZetikTestRunner::assertSame('dolibarr:2:commande:99:reprint:3', $reprint);
});

$runner->test('idempotency: rejects invalid segments and non-positive IDs', function (): void {
    ZetikTestRunner::assertThrows(
        InvalidArgumentException::class,
        fn () => ZetikIdempotency::buildInitialKey(0, 'SHIPPING_VALIDATE', 'shipping', 1, [])
    );
    ZetikTestRunner::assertThrows(
        InvalidArgumentException::class,
        fn () => ZetikIdempotency::buildInitialKey(1, 'BAD:EVENT', 'shipping', 1, [])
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

$runner->test('client: an error shows the sentence of zetik-edge, then its code, then the HTTP status', function (): void {
    $sentence = 'bad request: invalid character ` ` at position 4 for AI `420` (expected CSET 82)';
    $cases = [
        // The body of the answer, the reason after "HTTP 400: ", and the reason of a 401 or 403.
        [json_encode(['error' => 'bad_request', 'message' => $sentence]), $sentence, $sentence],
        ['{"error":"bad_request"}', 'bad_request', 'bad_request'],
        ['{"error":"bad_request","message":""}', 'bad_request', 'bad_request'],
        ['{"error":"bad_request","message":{"text":"x"}}', 'bad_request', 'bad_request'],
        ['{}', 'HTTP 400', 'HTTP 401'],
        ['', 'HTTP 400', 'HTTP 401'],
        ['{"error":{"code":7}}', 'HTTP 400', 'HTTP 401'],
        ["upstream is down\n", 'upstream is down', 'upstream is down'],
    ];
    foreach ($cases as [$body, $apiReason, $authReason]) {
        $client = new ZetikEdgeClient(
            baseUrl: 'http://127.0.0.1:8080',
            apiKey: 'ok_key',
            transport: new FakeHttpTransport([
                new ZetikHttpResponse(400, (string) $body),
                new ZetikHttpResponse(401, (string) $body),
            ])
        );
        try {
            $client->healthz();
            ZetikTestRunner::assertSame('an exception', 'none');
        } catch (ZetikApiException $error) {
            ZetikTestRunner::assertSame("HTTP 400: {$apiReason}", $error->getMessage());
            ZetikTestRunner::assertSame(400, $error->statusCode);
        }
        try {
            $client->healthz();
            ZetikTestRunner::assertSame('an exception', 'none');
        } catch (ZetikAuthException $error) {
            ZetikTestRunner::assertSame($authReason, $error->getMessage());
        }
    }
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
        'fk_product' => 12,
        'status' => 2,
    ];
    $moVars = ZetikPayloadMapper::buildVariables('MO_MODIFY', $mo, [], 'SKU-900');
    ZetikTestRunner::assertSame('MO_MODIFY', $moVars['event']);
    ZetikTestRunner::assertSame('MO2601-0055', $moVars['ref']);
    ZetikTestRunner::assertSame('SKU-900', $moVars['product_ref']);
    ZetikTestRunner::assertSame('50', (string) $moVars['qty']);

    $stock = (object) [
        'id' => 88,
        'entity' => 1,
        'product_id' => 12,
        'warehouse_id' => 3,
        'qty' => 10,
        'batch' => 'LOT-2026-A',
        'label' => 'Receipt dock 1',
    ];
    $stockVars = ZetikPayloadMapper::buildVariables('STOCK_MOVEMENT', $stock, [], 'SKU-900');
    ZetikTestRunner::assertSame('LOT-2026-A', $stockVars['batch']);
    ZetikTestRunner::assertSame('SKU-900', $stockVars['product_ref']);
});

// --- Slice 4: modZetikPrint Descriptor, Triggers & addMoreActionsButtons Hooks ---

$runner->test('descriptor: modZetikPrint declares GPL-3.0-or-later, triggers, hooks, and setup page', function (): void {
    $mod = new modZetikPrint(new FakeDoliDB());
    ZetikTestRunner::assertSame('ZetikPrint', $mod->name);
    ZetikTestRunner::assertSame('GPL-3.0-or-later', $mod->license);
    ZetikTestRunner::assertSame(1, $mod->module_parts['triggers'] ?? 0);
    $hooks = $mod->module_parts['hooks'] ?? [];
    ZetikTestRunner::assertTrue(is_array($hooks));
    foreach (['expeditioncard', 'ordercard', 'productcard', 'mocard'] as $ctx) {
        ZetikTestRunner::assertTrue(in_array($ctx, $hooks, true), "Missing hook context: $ctx");
    }
    ZetikTestRunner::assertTrue(in_array('setup.php@zetikprint', $mod->config_page_url, true));
    ZetikTestRunner::assertSame(['zetikprint@zetikprint'], $mod->langfiles);

    // Core looks for hooks and triggers under the lowercased module name.
    ZetikTestRunner::assertSame('MAIN_MODULE_ZETIKPRINT', $mod->const_name);

    $trigger = new InterfaceZetikPrintTriggers(new FakeDoliDB());
    ZetikTestRunner::assertSame($mod->version, $trigger->getVersion());
});

$runner->test('descriptor: module number is in the range reserved on the Dolibarr wiki and names the language keys', function (): void {
    $mod = new modZetikPrint(new FakeDoliDB());
    // Reserved for Zetik: https://wiki.dolibarr.org/index.php?title=List_of_modules_id
    ZetikTestRunner::assertTrue(
        $mod->numero >= 491790 && $mod->numero <= 491799,
        "Module number {$mod->numero} is outside the reserved range 491790-491799"
    );

    // Core reads the module name and description from keys that carry the number.
    $lang = (string) file_get_contents(dirname(__DIR__) . '/langs/en_US/zetikprint.lang');
    preg_match_all('/^Module(\d+)(Name|Desc)\s*=/m', $lang, $keys);
    ZetikTestRunner::assertSame([(string) $mod->numero, (string) $mod->numero], $keys[1]);
    ZetikTestRunner::assertSame(['Name', 'Desc'], $keys[2]);
});

$runner->test('triggers: dispatches verified events with deterministic Idempotency-Key and ignores MO_PRODUCE', function (): void {
    $conf = new Conf();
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
    $trigger = new InterfaceZetikPrintTriggers(new FakeDoliDB(), $transport);

    $events = [
        ['SHIPPING_VALIDATE', (object) ['id' => 11, 'entity' => 1, 'ref' => 'SH-11'], 'dolibarr:1:SHIPPING_VALIDATE:shipping:11:'],
        ['ORDER_VALIDATE', (object) ['id' => 22, 'entity' => 1, 'ref' => 'SO-22'], 'dolibarr:1:ORDER_VALIDATE:commande:22:'],
        ['PRODUCT_MODIFY', (object) ['id' => 33, 'entity' => 1, 'ref' => 'PRD-33'], 'dolibarr:1:PRODUCT_MODIFY:product:33:'],
        ['STOCK_MOVEMENT', (object) ['id' => 44, 'entity' => 1, 'batch' => 'B1'], 'dolibarr:1:STOCK_MOVEMENT:stock_movement:44:'],
        ['MO_MODIFY', (object) ['id' => 55, 'entity' => 1, 'ref' => 'MO-55'], 'dolibarr:1:MO_MODIFY:mo:55:'],
    ];

    foreach ($events as $idx => [$evName, $obj, $expectedPrefix]) {
        $rc = $trigger->runTrigger($evName, $obj, new User(), new Translate(), $conf);
        ZetikTestRunner::assertSame(1, $rc, "Trigger $evName should return 1 on success");
        $key = $transport->requests[$idx]['headers']['Idempotency-Key'] ?? '';
        ZetikTestRunner::assertTrue(str_starts_with($key, $expectedPrefix), "Unexpected key $key");
    }

    // Explicitly verify MO_PRODUCE is ignored even if present in config JSON
    $rcIgnored = $trigger->runTrigger('MO_PRODUCE', (object) ['id' => 66, 'entity' => 1, 'ref' => 'MO-66'], new User(), new Translate(), $conf);
    ZetikTestRunner::assertSame(0, $rcIgnored, 'MO_PRODUCE must be ignored and return 0');
    ZetikTestRunner::assertSame(5, count($transport->requests));
});

/**
 * @param array<string, mixed> $rule
 */
function shippingConf(array $rule = [], ?float $timeoutSeconds = null): Conf
{
    $conf = new Conf();
    $conf->global->ZETIK_EDGE_URL = 'http://192.168.10.25:8080';
    $conf->global->ZETIK_API_KEY = 'ztk_trigger_key_01';
    $conf->global->ZETIK_EVENT_MAPPINGS_JSON = json_encode([
        'SHIPPING_VALIDATE' => $rule + ['enabled' => true, 'pool_id' => 'pool-ship', 'template_commit_id' => 'sha512:ship'],
    ], JSON_THROW_ON_ERROR);
    if ($timeoutSeconds !== null) {
        $conf->global->ZETIK_TIMEOUT_SECONDS = (string) $timeoutSeconds;
    }
    return $conf;
}

/**
 * Validate a shipment the way core does: `newref` is set, `ref` is still provisional.
 *
 * @param array<string, mixed> $fields
 */
function validateShipment(FakeHttpTransport $transport, Conf $conf, array $fields = []): int
{
    $trigger = new InterfaceZetikPrintTriggers(new FakeDoliDB(), $transport);
    $shipment = (object) ($fields + ['id' => 77, 'entity' => 1, 'ref' => '(PROV77)', 'newref' => 'SH2601-0077']);
    $rc = $trigger->runTrigger('SHIPPING_VALIDATE', $shipment, new User(), new Translate(), $conf);

    // Core turns any entry here into a failed document operation.
    ZetikTestRunner::assertSame([], $trigger->errors);
    return $rc;
}

$runner->test('triggers: a failed print warns the user and never blocks the document', function (): void {
    FakeDolibarrOutput::reset();
    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(502, '{"error":"edge printer unreachable"}'),
    ]);

    ZetikTestRunner::assertSame(0, validateShipment($transport, shippingConf()));

    ZetikTestRunner::assertSame(1, count(FakeDolibarrOutput::$messages));
    ['message' => $message, 'style' => $style] = FakeDolibarrOutput::$messages[0];
    ZetikTestRunner::assertSame('warnings', $style);
    ZetikTestRunner::assertContains('The label was not printed', $message);
    ZetikTestRunner::assertContains('edge printer unreachable', $message);
    ZetikTestRunner::assertSame(1, count(FakeDolibarrOutput::$log));
    ZetikTestRunner::assertContains('edge printer unreachable', FakeDolibarrOutput::$log[0]['message']);
});

$runner->test('triggers: text the Edge cannot receive warns the user and never blocks the document', function (): void {
    FakeDolibarrOutput::reset();
    $rc = validateShipment(new FakeHttpTransport(), shippingConf(), ['tracking_number' => "bad utf-8 \xC3"]);
    ZetikTestRunner::assertSame(0, $rc);
    ZetikTestRunner::assertContains('The label was not printed', FakeDolibarrOutput::$messages[0]['message']);
});

/**
 * @return array<string, mixed>
 */
function sentPrint(FakeHttpTransport $transport, int $index = 0): array
{
    return json_decode((string) $transport->requests[$index]['body'], true, 16, JSON_THROW_ON_ERROR);
}

function printedResponses(int $count): FakeHttpTransport
{
    return new FakeHttpTransport(array_fill(0, $count, new ZetikHttpResponse(200, '{"status":"COMPLETED"}')));
}

$runner->test('triggers: the label carries the final reference, not the provisional one', function (): void {
    $transport = printedResponses(1);
    ZetikTestRunner::assertSame(1, validateShipment($transport, shippingConf(['field_map' => ['shipment' => 'ref']])));

    $variables = sentPrint($transport)['variables'];
    ZetikTestRunner::assertSame('SH2601-0077', $variables['ref']);
    ZetikTestRunner::assertSame('SH2601-0077', $variables['shipment']);
});

/**
 * What core passes to the trigger. Neither class has a product reference, only an id:
 * mrp/class/mo.class.php ($fk_product) and product/stock/class/mouvementstock.class.php ($product_id).
 *
 * @return array<string, object>
 */
function objectsNamingAProduct(int $productId): array
{
    $common = ['db' => new FakeDoliDB(), 'id' => 55, 'entity' => 1, 'label' => 'Night batch', 'qty' => 50];
    return [
        'MO_MODIFY' => (object) ($common + ['ref' => 'MO2601-0055', 'fk_product' => $productId, 'status' => 1]),
        'STOCK_MOVEMENT' => (object) ($common + ['product_id' => $productId, 'warehouse_id' => 3]),
    ];
}

function productConf(string $event): Conf
{
    $conf = shippingConf();
    $conf->global->ZETIK_EVENT_MAPPINGS_JSON = json_encode([
        $event => ['enabled' => true, 'pool_id' => 'pool-1', 'template_commit_id' => 'sha512:p'],
    ], JSON_THROW_ON_ERROR);
    return $conf;
}

$runner->test('triggers: manufacturing and stock labels name the product', function (): void {
    Product::$refs = [12 => 'SKU-900'];
    foreach (objectsNamingAProduct(12) as $event => $object) {
        $transport = new FakeHttpTransport([new ZetikHttpResponse(202, '{"job_id":"job_1"}')]);
        $trigger = new InterfaceZetikPrintTriggers(new FakeDoliDB(), $transport);
        ZetikTestRunner::assertSame(1, $trigger->runTrigger($event, $object, new User(), new Translate(), productConf($event)));
        ZetikTestRunner::assertSame('SKU-900', sentPrint($transport)['variables']['product_ref'], $event);
    }
});

$runner->test('triggers: a product that cannot be read warns the user instead of printing a label without it', function (): void {
    Product::$refs = [];
    foreach (objectsNamingAProduct(12) as $event => $object) {
        FakeDolibarrOutput::reset();
        $transport = new FakeHttpTransport();
        $trigger = new InterfaceZetikPrintTriggers(new FakeDoliDB(), $transport);
        ZetikTestRunner::assertSame(0, $trigger->runTrigger($event, $object, new User(), new Translate(), productConf($event)));
        ZetikTestRunner::assertSame([], $transport->requests, $event);
        ZetikTestRunner::assertContains('The label was not printed', FakeDolibarrOutput::$messages[0]['message']);
    }
});

$runner->test('triggers: the same label keeps its key and a changed label gets a new one', function (): void {
    $transport = printedResponses(6);
    validateShipment($transport, shippingConf());
    validateShipment($transport, shippingConf());
    validateShipment($transport, shippingConf(), ['tracking_number' => 'NEW-TRACKING']);
    validateShipment($transport, shippingConf(['template_commit_id' => 'sha512:other']));
    validateShipment($transport, shippingConf(['quantity' => 2]));
    validateShipment($transport, shippingConf(['pool_id' => 'pool-other']));

    $keys = array_map(static fn (array $request): string => $request['headers']['Idempotency-Key'], $transport->requests);
    ZetikTestRunner::assertSame($keys[0], $keys[1]);
    // The Edge answers 409 when a key comes back with a different payload.
    ZetikTestRunner::assertSame(5, count(array_unique($keys)));
});

$runner->test('triggers: the user waits at most 5 seconds, or the shorter configured timeout', function (): void {
    foreach ([[null, 5.0], [60.0, 5.0], [3.0, 3.0]] as [$configured, $expected]) {
        $transport = printedResponses(1);
        validateShipment($transport, shippingConf([], $configured));
        ZetikTestRunner::assertSame($expected, $transport->requests[0]['timeoutSeconds']);
    }
});

$runner->test('triggers: a print without a reply is reported as unconfirmed, not as failed', function (): void {
    FakeDolibarrOutput::reset();
    $transport = new FakeHttpTransport([new ZetikHttpNoReplyException('Operation timed out after 5001 milliseconds')]);
    ZetikTestRunner::assertSame(0, validateShipment($transport, shippingConf()));

    $message = FakeDolibarrOutput::$messages[0]['message'];
    ZetikTestRunner::assertContains('Check the printer before you print again', $message);
    ZetikTestRunner::assertNotContains('was not printed', $message);
    ZetikTestRunner::assertContains('Operation timed out', FakeDolibarrOutput::$log[0]['message']);
});

$runner->test('triggers: a replayed failed job warns the user although the Edge answers 200', function (): void {
    // crates/zetik-edge/src/print_pipeline.rs replays a FAILED job with a success code.
    FakeDolibarrOutput::reset();
    $transport = new FakeHttpTransport([
        new ZetikHttpResponse(200, '{"job_id":"job_9","status":"FAILED","deduplicated":true}'),
    ]);
    ZetikTestRunner::assertSame(0, validateShipment($transport, shippingConf()));
    ZetikTestRunner::assertContains('job_9', FakeDolibarrOutput::$messages[0]['message']);
});

/**
 * Call a hook the way HookManager::executeHooks() does and return what the page shows.
 *
 * Core clears `results` and `resprints` after each call, and treats a non-empty `error` or
 * `errors` as a failure. The document cards never print what a hook leaves in `resprints`.
 */
function runHook(ActionsZetikPrint $hook, string $method, string $context, ?object $object, mixed $action = ''): string
{
    $hook->error = '';
    $hook->errors = [];
    $parameters = ['context' => $context . ':globalcard', 'currentcontext' => $context];
    ob_start();
    try {
        $rc = $hook->$method($parameters, $object, $action, new stdClass());
    } finally {
        $html = (string) ob_get_clean();
    }

    // A positive result would replace the standard buttons or actions of the card.
    ZetikTestRunner::assertSame(0, $rc);
    ZetikTestRunner::assertSame('', $hook->error);
    ZetikTestRunner::assertSame([], $hook->errors);
    $hook->results = [];
    $hook->resprints = null;
    return $html;
}

/**
 * @param array<int, string> $granted
 */
function openCardAs(array $granted, Conf $conf): void
{
    FakeDolibarrOutput::reset();
    $GLOBALS['conf'] = $conf;
    $GLOBALS['langs'] = new Translate();
    $GLOBALS['user'] = new User();
    $GLOBALS['user']->login = 'jdoe';
    $GLOBALS['user']->granted = $granted;
    $_SERVER['PHP_SELF'] = '/expedition/card.php';
}

function buttonConf(): Conf
{
    $conf = shippingConf(['enabled' => false]);
    $conf->global->ZETIK_DEFAULT_POOL_ID = 'pool-default';
    return $conf;
}

function validatedShipment(): object
{
    return (object) ['id' => 77, 'entity' => 1, 'ref' => 'SH2601-0077', 'status' => 1];
}

/** Submit the print form with the given hidden field values. */
function clickPrint(ActionsZetikPrint $hook, object $object, array $post = [], string $context = 'expeditioncard'): void
{
    $_SERVER['REQUEST_METHOD'] = 'POST';
    $_POST = $post + ['action' => 'zetik_print_label', 'token' => 'token-of-this-post', 'zetik_print_number' => '123456'];
    runHook($hook, 'doActions', $context, $object, $_POST['action']);
}

$runner->test('button: each supported card shows a POST form to a user who may change the document', function (): void {
    $cards = [
        ['expeditioncard', 'expedition.creer', []],
        ['ordercard', 'commande.creer', []],
        ['productcard', 'produit.creer', ['type' => 0]],
        ['productcard', 'service.creer', ['type' => 1]],
        ['mocard', 'mrp.write', []],
    ];
    foreach ($cards as [$context, $right, $fields]) {
        $object = (object) ($fields + ['id' => 42, 'ref' => 'X<script>', 'status' => 1]);
        $hook = new ActionsZetikPrint(new FakeDoliDB());

        openCardAs([$right], buttonConf());
        $html = runHook($hook, 'addMoreActionsButtons', $context, $object);
        ZetikTestRunner::assertContains('<form method="POST" action="/expedition/card.php?id=42"', $html, $context);
        ZetikTestRunner::assertContains('name="token" value="token-for-next-post"', $html);
        ZetikTestRunner::assertContains('name="action" value="zetik_print_label"', $html);
        ZetikTestRunner::assertContains('Print Zetik Label', $html);
        ZetikTestRunner::assertNotContains('<script>', $html);

        openCardAs(['other.creer'], buttonConf());
        ZetikTestRunner::assertSame('', runHook($hook, 'addMoreActionsButtons', $context, $object), $context);
    }
});

$runner->test('button: stays hidden when the card cannot print', function (): void {
    $hook = new ActionsZetikPrint(new FakeDoliDB());
    $show = static function (Conf $conf, ?object $object, string $context = 'expeditioncard') use ($hook): string {
        openCardAs(['expedition.creer', 'commande.creer', 'mrp.write', 'produit.creer'], $conf);
        return runHook($hook, 'addMoreActionsButtons', $context, $object, null);
    };
    $with = static fn (array $fields): object => (object) ($fields + ['id' => 77, 'ref' => 'SH1']);

    ZetikTestRunner::assertSame('', $show(buttonConf(), $with(['status' => 0])), 'draft');
    ZetikTestRunner::assertSame('', $show(buttonConf(), $with(['status' => -1])), 'cancelled');
    ZetikTestRunner::assertSame('', $show(buttonConf(), $with(['status' => 9]), 'mocard'), 'cancelled MO');
    ZetikTestRunner::assertSame('', $show(buttonConf(), (object) ['id' => 0, 'status' => 1]), 'new document');
    ZetikTestRunner::assertSame('', $show(buttonConf(), null), 'no document');
    ZetikTestRunner::assertSame('', $show(buttonConf(), validatedShipment(), 'invoicecard'), 'other card');
    ZetikTestRunner::assertSame('', $show(new Conf(), validatedShipment()), 'not paired');
    ZetikTestRunner::assertSame('', $show(shippingConf(['pool_id' => '']), validatedShipment()), 'no pool');

    // Dolibarr 18 orders and shipments only fill `statut`; products have no draft state.
    ZetikTestRunner::assertContains('<form', $show(buttonConf(), $with(['status' => null, 'statut' => 1])));
    ZetikTestRunner::assertSame('', $show(buttonConf(), $with(['statut' => 0])));
    ZetikTestRunner::assertContains('<form', $show(buttonConf(), $with(['status' => 0, 'type' => 0]), 'productcard'));
});

$runner->test('button: a click prints with the event rule, even when automatic printing is off', function (): void {
    openCardAs(['expedition.creer'], buttonConf());
    $transport = printedResponses(1);
    clickPrint(new ActionsZetikPrint(new FakeDoliDB(), $transport), validatedShipment());

    $sent = sentPrint($transport);
    ZetikTestRunner::assertSame('pool-ship', $sent['pool_id']);
    ZetikTestRunner::assertSame('sha512:ship', $sent['template_commit_id']);
    ZetikTestRunner::assertSame('SH2601-0077', $sent['variables']['ref']);
    ZetikTestRunner::assertSame('jdoe', $sent['reprint_operator']);
    ZetikTestRunner::assertSame('dolibarr:1:shipping:77:reprint:123456', $transport->requests[0]['headers']['Idempotency-Key']);
    // The button keeps the configured timeout, unlike the triggers.
    ZetikTestRunner::assertSame(15.0, $transport->requests[0]['timeoutSeconds']);
    ZetikTestRunner::assertSame(
        [['message' => 'The label was printed.', 'style' => 'mesgs']],
        FakeDolibarrOutput::$messages
    );
});

$runner->test('button: every page display gets its own print number', function (): void {
    $hook = new ActionsZetikPrint(new FakeDoliDB());
    $numbers = [];
    for ($i = 0; $i < 2; $i++) {
        openCardAs(['expedition.creer'], buttonConf());
        $html = runHook($hook, 'addMoreActionsButtons', 'expeditioncard', validatedShipment());
        preg_match('/name="zetik_print_number" value="([1-9]\d*)"/', $html, $m);
        $numbers[] = $m[1] ?? 'missing';
    }
    ZetikTestRunner::assertNotContains('missing', implode(' ', $numbers));
    ZetikTestRunner::assertTrue($numbers[0] !== $numbers[1]);
});

$runner->test('button: the server refuses a click the page would not have offered', function (): void {
    $draft = (object) ['id' => 77, 'ref' => '(PROV77)', 'status' => 0];
    $refused = [
        'wrong token' => [['expedition.creer'], validatedShipment(), ['token' => 'forged']],
        'no right' => [['expedition.lire'], validatedShipment(), []],
        'draft' => [['expedition.creer'], $draft, []],
        'no number' => [['expedition.creer'], validatedShipment(), ['zetik_print_number' => '']],
        'bad number' => [['expedition.creer'], validatedShipment(), ['zetik_print_number' => '-4']],
        'array number' => [['expedition.creer'], validatedShipment(), ['zetik_print_number' => ['1']]],
    ];
    foreach ($refused as $case => [$granted, $object, $post]) {
        openCardAs($granted, buttonConf());
        $transport = printedResponses(1);
        clickPrint(new ActionsZetikPrint(new FakeDoliDB(), $transport), $object, $post);
        ZetikTestRunner::assertSame([], $transport->requests, $case);
        ZetikTestRunner::assertSame('errors', FakeDolibarrOutput::$messages[0]['style'] ?? null, $case);
    }

    // A link cannot print, and other actions of the card are left alone.
    foreach (['zetik_print_label' => 'errors', 'confirm_valid' => null] as $action => $style) {
        openCardAs(['expedition.creer'], buttonConf());
        $_POST = ['token' => 'token-of-this-post', 'zetik_print_number' => '1'];
        $transport = printedResponses(1);
        runHook(new ActionsZetikPrint(new FakeDoliDB(), $transport), 'doActions', 'expeditioncard', validatedShipment(), $action);
        ZetikTestRunner::assertSame([], $transport->requests);
        ZetikTestRunner::assertSame($style, FakeDolibarrOutput::$messages[0]['style'] ?? null);
    }
});

$runner->test('button: a failed print warns the user on the same page', function (): void {
    openCardAs(['expedition.creer'], buttonConf());
    $transport = new FakeHttpTransport([new ZetikHttpResponse(502, '{"error":"edge printer unreachable"}')]);
    clickPrint(new ActionsZetikPrint(new FakeDoliDB(), $transport), validatedShipment());
    ZetikTestRunner::assertSame('warnings', FakeDolibarrOutput::$messages[0]['style']);
    ZetikTestRunner::assertContains('edge printer unreachable', FakeDolibarrOutput::$messages[0]['message']);
});

$runner->test('setup: names the old install directory while it exists, never the running one', function (): void {
    $root = sys_get_temp_dir() . '/zetik-old-install-' . bin2hex(random_bytes(6));
    $custom = $root . '/custom';
    $old = $custom . '/dolibarr_zetik_print';
    mkdir($old, 0700, true);
    try {
        ZetikTestRunner::assertSame([$old], ZetikOldInstall::directories($custom . '/zetikprint', $root));
        // The module may also be installed directly in the document root.
        ZetikTestRunner::assertSame([$old], ZetikOldInstall::directories($root . '/zetikprint', $root));
        ZetikTestRunner::assertSame([], ZetikOldInstall::directories($old, $root));
    } finally {
        rmdir($old);
        rmdir($custom);
        rmdir($root);
    }
    ZetikTestRunner::assertSame([], ZetikOldInstall::directories($custom . '/zetikprint', $root));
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

$runner->test('transport: tells a lost reply from a request that never left', function (): void {
    $transport = new ZetikNativeHttpTransport();

    // Bound but never accepted: the kernel completes the connection, nobody answers.
    $server = stream_socket_server('tcp://127.0.0.1:0');
    ZetikTestRunner::assertTrue(is_resource($server));
    $url = 'http://' . stream_socket_get_name($server, false) . '/api/v1/print';
    ZetikTestRunner::assertThrows(
        ZetikHttpNoReplyException::class,
        fn () => $transport->request('POST', $url, [], '{}', 1.0)
    );
    fclose($server);

    // Same port, now closed: the connection is refused.
    $refused = null;
    try {
        $transport->request('POST', $url, [], '{}', 1.0);
    } catch (RuntimeException $err) {
        $refused = $err::class;
    }
    ZetikTestRunner::assertSame(RuntimeException::class, $refused);
});

exit($runner->run());
