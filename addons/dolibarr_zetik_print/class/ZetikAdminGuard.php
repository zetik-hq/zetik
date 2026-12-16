<?php
/* Copyright (C) 2026 Zetik Contributors
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * HTTP method (POST) and constant-time CSRF token guard for admin setup actions.
 */

declare(strict_types=1);

class ZetikCsrfException extends RuntimeException
{
}

final class ZetikAdminGuard
{
    /** @var array<int, string> */
    public const MUTATING_ACTIONS = [
        'pair',
        'save_config',
        'test_connection',
    ];

    public static function isMutatingAction(string $action): bool
    {
        return in_array($action, self::MUTATING_ACTIONS, true);
    }

    /**
     * Enforce HTTP POST and constant-time CSRF token verification for state-changing admin actions.
     *
     * @throws ZetikCsrfException When the request is not POST or the CSRF token does not match.
     */
    public static function verifyPostAndCsrf(
        string $requestMethod,
        string $submittedToken,
        string $sessionToken
    ): void {
        if (strtoupper(trim($requestMethod)) !== 'POST') {
            throw new ZetikCsrfException('State-changing admin actions require HTTP POST');
        }

        if ($sessionToken === '' || $submittedToken === '' || !hash_equals($sessionToken, $submittedToken)) {
            throw new ZetikCsrfException('Invalid or missing CSRF token');
        }
    }
}
