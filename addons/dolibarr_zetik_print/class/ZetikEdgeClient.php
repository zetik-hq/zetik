<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * Pure-PHP HTTP/Relay client for Community or Pro Zetik Edge REST APIs.
 */

declare(strict_types=1);

require_once __DIR__ . '/ZetikPairing.php';
require_once __DIR__ . '/ZetikHttpTransport.php';

class ZetikClientException extends RuntimeException
{
}

class ZetikTransportException extends ZetikClientException
{
}

/** The request left but no complete reply came back: the Edge may have printed. */
final class ZetikUnconfirmedException extends ZetikTransportException
{
}

class ZetikAuthException extends ZetikClientException
{
}

class ZetikApiException extends ZetikClientException
{
    public function __construct(
        public readonly int $statusCode,
        public readonly string $apiMessage
    ) {
        parent::__construct(sprintf('HTTP %d: %s', $statusCode, $apiMessage));
    }
}

final class ZetikEdgeClient
{
    private string $edgeUrl;
    private ?string $relayUrl;
    private ?string $nodeId;
    private string $connectionMode;
    private string $apiKey;
    private float $timeoutSeconds;
    private bool $verifyTls;
    private ZetikHttpTransportInterface $transport;

    public function __construct(
        string $baseUrl,
        string $apiKey,
        string $connectionMode = 'lan',
        ?string $nodeId = null,
        ?string $relayUrl = null,
        float $timeoutSeconds = 15.0,
        bool $verifyTls = true,
        ?ZetikHttpTransportInterface $transport = null
    ) {
        if (!in_array($connectionMode, ['lan', 'cloud_relay'], true)) {
            throw new ZetikClientException("Unsupported connection_mode `{$connectionMode}`");
        }
        $this->connectionMode = $connectionMode;
        $this->nodeId = ($nodeId !== null && trim($nodeId) !== '') ? trim($nodeId) : null;
        try {
            $this->edgeUrl = ZetikPairing::validateHttpUrl($baseUrl, 'base_url');
            $this->relayUrl = ($relayUrl !== null && trim($relayUrl) !== '')
                ? ZetikPairing::validateHttpUrl($relayUrl, 'relay_url')
                : null;
        } catch (ZetikPairingException $err) {
            throw new ZetikClientException($err->getMessage(), 0, $err);
        }

        if ($this->connectionMode === 'cloud_relay') {
            if ($this->relayUrl === null) {
                throw new ZetikClientException('relay_url is required in cloud_relay mode');
            }
            if ($this->nodeId === null) {
                throw new ZetikClientException('node_id is required in cloud_relay mode');
            }
        }

        $this->apiKey = trim($apiKey);
        $this->timeoutSeconds = max(1.0, $timeoutSeconds);
        $this->verifyTls = $verifyTls;
        $this->transport = $transport ?? new ZetikNativeHttpTransport();
    }

    public function endpointRoot(): string
    {
        if ($this->connectionMode === 'cloud_relay') {
            $suffix = '/nodes/' . rawurlencode((string) $this->nodeId);
            $relay = (string) $this->relayUrl;
            if (str_ends_with($relay, $suffix)) {
                return $relay;
            }
            return $relay . $suffix;
        }
        return $this->edgeUrl;
    }

    /**
     * Redact API key from var_dump/print_r output.
     *
     * @return array<string, mixed>
     */
    public function __debugInfo(): array
    {
        return [
            'connectionMode' => $this->connectionMode,
            'nodeId' => $this->nodeId,
            'endpointRoot' => $this->endpointRoot(),
            'apiKey' => '[REDACTED]',
        ];
    }

    /**
     * Decode a `ztk_pair_...` key and exchange it via `POST /api/v1/auth/pair`.
     *
     * @return array<string, mixed>
     */
    public static function pair(
        string $pairingKey,
        ?string $connectorName = null,
        ?ZetikHttpTransportInterface $transport = null,
        float $timeoutSeconds = 15.0,
        bool $verifyTls = true
    ): array {
        $decoded = ZetikPairing::decode($pairingKey);
        $tempClient = new self(
            baseUrl: $decoded->edgeUrl,
            apiKey: '',
            connectionMode: $decoded->connectionMode(),
            nodeId: $decoded->nodeId,
            relayUrl: $decoded->relayUrl,
            timeoutSeconds: $timeoutSeconds,
            verifyTls: $verifyTls,
            transport: $transport
        );

        $body = ['pairing_key' => trim($pairingKey)];
        if ($connectorName !== null && trim($connectorName) !== '') {
            $body['connector_name'] = trim($connectorName);
        }

        $result = $tempClient->request('POST', '/api/v1/auth/pair', $body);
        if (!is_array($result)) {
            throw new ZetikClientException('Pairing response must be a JSON object');
        }
        return $result;
    }

    /**
     * Call `GET /healthz`.
     *
     * @return array<string, mixed>
     */
    public function healthz(): array
    {
        $result = $this->request('GET', '/healthz');
        return is_array($result) ? $result : [];
    }

    /**
     * Call `GET /api/v1/pools`.
     *
     * @return array<int, array<string, mixed>>
     */
    public function listPools(): array
    {
        $result = $this->request('GET', '/api/v1/pools');
        return is_array($result) ? array_values($result) : [];
    }

    /**
     * Call `GET /api/v1/templates`.
     *
     * @return array<int, array<string, mixed>>
     */
    public function listTemplates(): array
    {
        $result = $this->request('GET', '/api/v1/templates');
        return is_array($result) ? array_values($result) : [];
    }

    /**
     * Call `POST /api/v1/print` with an explicit `Idempotency-Key` header.
     *
     * @param array<string, mixed> $variables
     * @return array<string, mixed>
     */
    public function printSingle(
        string $poolId,
        string $idempotencyKey,
        array $variables,
        ?string $templateCommitId = null,
        string $format = 'ZPL2',
        int $quantity = 1,
        ?string $reprintReason = null,
        ?string $reprintOperator = null
    ): array {
        $body = [
            'pool_id' => $poolId,
            'variables' => $variables,
            'format' => $format,
            'quantity' => max(1, $quantity),
        ];
        if ($templateCommitId !== null && trim($templateCommitId) !== '') {
            $body['template_commit_id'] = trim($templateCommitId);
        }
        if ($reprintReason !== null && trim($reprintReason) !== '') {
            $body['reprint_reason'] = trim($reprintReason);
        }
        if ($reprintOperator !== null && trim($reprintOperator) !== '') {
            $body['reprint_operator'] = trim($reprintOperator);
        }

        $result = $this->request(
            'POST',
            '/api/v1/print',
            $body,
            ['Idempotency-Key' => $idempotencyKey]
        );
        return is_array($result) ? $result : [];
    }

    /**
     * Call `POST /api/v1/print/batch` with an explicit `Idempotency-Key` header.
     *
     * @param array<int, array<string, mixed>> $items
     * @return array<string, mixed>
     */
    public function printBatch(
        string $poolId,
        string $idempotencyKey,
        array $items,
        ?string $templateCommitId = null,
        string $format = 'ZPL2'
    ): array {
        $body = [
            'pool_id' => $poolId,
            'format' => $format,
            'items' => $items,
        ];
        if ($templateCommitId !== null && trim($templateCommitId) !== '') {
            $body['template_commit_id'] = trim($templateCommitId);
        }

        $result = $this->request(
            'POST',
            '/api/v1/print/batch',
            $body,
            ['Idempotency-Key' => $idempotencyKey]
        );
        return is_array($result) ? $result : [];
    }

    /**
     * Call `GET /api/v1/jobs/{job_id}`.
     *
     * @return array<string, mixed>
     */
    public function getJob(string $jobId): array
    {
        $encoded = rawurlencode(trim($jobId));
        $result = $this->request('GET', '/api/v1/jobs/' . $encoded);
        return is_array($result) ? $result : [];
    }

    /**
     * @param array<string, mixed>|null $jsonBody
     * @param array<string, string> $extraHeaders
     */
    private function request(
        string $method,
        string $path,
        ?array $jsonBody = null,
        array $extraHeaders = []
    ): mixed {
        $url = $this->endpointRoot() . $path;
        $headers = [
            'Accept' => 'application/json',
            'Content-Type' => 'application/json',
        ];
        if ($this->apiKey !== '') {
            $headers['Authorization'] = 'Bearer ' . $this->apiKey;
        }
        foreach ($extraHeaders as $k => $v) {
            $headers[$k] = $v;
        }

        $encodedBody = null;
        if ($jsonBody !== null) {
            try {
                $encodedBody = json_encode($jsonBody, JSON_THROW_ON_ERROR);
            } catch (JsonException $err) {
                throw new ZetikClientException('Failed to encode request JSON: ' . $err->getMessage(), 0, $err);
            }
        }

        try {
            $response = $this->transport->request(
                $method,
                $url,
                $headers,
                $encodedBody,
                $this->timeoutSeconds,
                $this->verifyTls
            );
        } catch (ZetikTransportException $err) {
            throw $err;
        } catch (ZetikHttpNoReplyException $err) {
            throw new ZetikUnconfirmedException($err->getMessage(), 0, $err);
        } catch (Throwable $err) {
            throw new ZetikTransportException($err->getMessage(), 0, $err);
        }

        return $this->decodeResponse($response);
    }

    private function decodeResponse(ZetikHttpResponse $response): mixed
    {
        $payload = [];
        if (trim($response->body) !== '') {
            try {
                $payload = json_decode($response->body, true, 32, JSON_THROW_ON_ERROR);
            } catch (JsonException) {
                $payload = ['error' => trim($response->body)];
            }
        }

        $status = $response->statusCode;
        if ($status === 401 || $status === 403) {
            throw new ZetikAuthException(self::errorReason($payload, $status));
        }

        if ($status < 200 || $status >= 300) {
            throw new ZetikApiException($status, self::errorReason($payload, $status));
        }

        return $payload;
    }

    /** The sentence of a zetik-edge error (`message`), else its code (`error`), else the HTTP status. */
    private static function errorReason(mixed $payload, int $status): string
    {
        if (is_array($payload)) {
            foreach (['message', 'error'] as $key) {
                if (isset($payload[$key]) && is_string($payload[$key]) && trim($payload[$key]) !== '') {
                    return $payload[$key];
                }
            }
        }
        return "HTTP {$status}";
    }
}
