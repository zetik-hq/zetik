<?php
/* Runs inside the disposable dolibarr/dolibarr container, after the Zetik module is enabled:
 * creates synthetic documents, then pairs the module with the Edge.
 *
 * Reads {"pairing_key", "pool_id"} on stdin and prints the document ids as JSON.
 */

declare(strict_types=1);

define('NOSESSION', 1);
require '/var/www/html/master.inc.php';
require_once DOL_DOCUMENT_ROOT . '/core/lib/admin.lib.php';
require_once DOL_DOCUMENT_ROOT . '/societe/class/societe.class.php';
require_once DOL_DOCUMENT_ROOT . '/product/class/product.class.php';
require_once DOL_DOCUMENT_ROOT . '/commande/class/commande.class.php';
require_once DOL_DOCUMENT_ROOT . '/expedition/class/expedition.class.php';

function check(int $result, string $step, mixed $object = null): int
{
    if ($result < 0) {
        fwrite(STDERR, "{$step} failed: " . ($object->error ?? '') . ' ' . implode(' ', $object->errors ?? []) . "\n");
        exit(1);
    }
    return $result;
}

$input = json_decode((string) stream_get_contents(STDIN, 65536), true, 4, JSON_THROW_ON_ERROR);

check($user->fetch(0, 'admin'), 'fetch admin', $user);

foreach (
    [
        'MAIN_INFO_SOCIETE_NOM' => 'DEMO WAREHOUSE NORTH',
        'MAIN_INFO_SOCIETE_COUNTRY' => '1:FR:France',
        'MAIN_LANG_DEFAULT' => 'en_US',
        'STOCK_WAREHOUSE_NOT_REQUIRED_FOR_SHIPMENTS' => '1',
    ] as $name => $value
) {
    dolibarr_set_const($db, $name, $value, 'chaine', 0, '', 1);
}

foreach (['modSociete', 'modProduct', 'modStock', 'modCommande', 'modExpedition', 'modMrp'] as $module) {
    $result = activateModule($module);
    if (!empty($result['errors'])) {
        fwrite(STDERR, "activate {$module}: " . implode(' ', $result['errors']) . "\n");
        exit(1);
    }
}
$conf->setValues($db);
// Dolibarr 20 renamed getrights() to loadRights().
method_exists($user, 'loadRights') ? $user->loadRights('', 1) : $user->getrights('', 1);

$customer = new Societe($db);
$customer->name = 'SAMPLE CUSTOMER 01';
$customer->client = 1;
$customer->code_client = 'auto';
$customer->country_id = 1;
$customerId = check($customer->create($user), 'create customer', $customer);

$product = new Product($db);
$product->ref = 'DEMO-GRANOLA-500';
$product->label = 'Demo Granola 500 g';
$product->status = 1;
$product->status_buy = 1;
$product->price = 4.5;
$product->price_base_type = 'HT';
$product->tva_tx = 5.5;
// GS1 prefix 952 is reserved for demonstrations and examples.
$product->barcode = '9521234543213';
$productId = check($product->create($user), 'create product', $product);

$order = new Commande($db);
$order->socid = $customerId;
$order->date = dol_mktime(8, 0, 0, 12, 15, 2026);
$orderId = check($order->create($user), 'create order', $order);
$orderLineId = check($order->addline('Demo Granola 500 g', 4.5, 48, 5.5, 0, 0, $productId), 'add order line', $order);
check($order->fetch($orderId), 'fetch order', $order);
check($order->valid($user), 'validate order', $order);

$shipmentIds = [];
for ($i = 0; $i < 2; $i++) {
    $shipment = new Expedition($db);
    $shipment->socid = $customerId;
    $shipment->origin = 'commande';
    $shipment->origin_id = $orderId;
    $shipment->date_delivery = dol_mktime(8, 0, 0, 12, 16, 2026);
    check($shipment->addline(0, $orderLineId, 24), 'add shipment line', $shipment);
    $shipmentIds[] = check($shipment->create($user), 'create shipment', $shipment);
}

require_once DOL_DOCUMENT_ROOT . '/mrp/class/mo.class.php';
$mo = new Mo($db);
$mo->ref = '(PROV)';
$mo->label = 'Demo Granola batch';
$mo->fk_product = $productId;
$mo->qty = 10;
$mo->mrptype = 0;
$mo->status = Mo::STATUS_DRAFT;
$moId = check($mo->create($user), 'create manufacturing order', $mo);
check($mo->fetch($moId), 'fetch manufacturing order', $mo);
check($mo->validate($user), 'validate manufacturing order', $mo);

require_once DOL_DOCUMENT_ROOT . '/product/stock/class/entrepot.class.php';
$warehouse = new Entrepot($db);
$warehouse->label = 'Demo Warehouse';
$warehouse->statut = Entrepot::STATUS_OPEN_ALL;
$warehouseId = check($warehouse->create($user), 'create warehouse', $warehouse);

// Pairing goes through the module's own client, not the setup form.
dol_include_once('/zetikprint/class/ZetikEdgeClient.php');
$paired = ZetikEdgeClient::pair((string) $input['pairing_key'], 'dolibarr-e2e');
$rule = static fn (bool $enabled): array => ['enabled' => $enabled, 'pool_id' => $input['pool_id']];
foreach (
    [
        'ZETIK_EDGE_URL' => (string) $paired['edge_url'],
        'ZETIK_NODE_ID' => (string) $paired['node_id'],
        'ZETIK_API_KEY' => (string) $paired['api_key'],
        'ZETIK_CONNECTION_MODE' => 'lan',
        'ZETIK_EVENT_MAPPINGS_JSON' => json_encode([
            'SHIPPING_VALIDATE' => $rule(true),
            'ORDER_VALIDATE' => $rule(true),
            'PRODUCT_MODIFY' => $rule(false),
            'STOCK_MOVEMENT' => $rule(true),
            'MO_MODIFY' => $rule(true),
        ], JSON_THROW_ON_ERROR),
    ] as $name => $value
) {
    check(dolibarr_set_const($db, $name, $value, 'chaine', 0, '', 1), "set {$name}", $db);
}

echo json_encode([
    'shipments' => $shipmentIds,
    'order' => $orderId,
    'product' => $productId,
    'mo' => $moId,
    'warehouse' => $warehouseId,
]), "\n";
