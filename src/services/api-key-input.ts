/** Strict credential-issuance inputs: never coerce client values into authority. */
export const API_KEY_PERMISSIONS = ['read', 'write', 'admin'] as const;
export type ApiKeyPermission = typeof API_KEY_PERMISSIONS[number];
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const INPUT_FIELDS = new Set(['name', 'agent_id', 'permissions', 'rate_limit', 'expires_at']);

export interface ApiKeyInput {
    name: string;
    agentId: string | null;
    permissions: ApiKeyPermission[];
    rateLimit: number;
    expiresAt: Date | null;
}

export class ApiKeyInputError extends Error {}

export function isPermissionSet(value: unknown): value is ApiKeyPermission[] {
    return Array.isArray(value) && value.length <= API_KEY_PERMISSIONS.length
        && value.every(item => typeof item === 'string' && (API_KEY_PERMISSIONS as readonly string[]).includes(item))
        && new Set(value).size === value.length;
}

/** Accept calendar-valid RFC3339 timestamps with an explicit timezone. */
function expiration(value: unknown): Date | null {
    if (value === undefined || value === null) return null;
    if (typeof value !== 'string') throw new ApiKeyInputError('expires_at must be a future timezone-qualified timestamp or null');
    const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d{1,3})?(Z|[+-]\d{2}:\d{2})$/.exec(value);
    if (!match) throw new ApiKeyInputError('expires_at must be a future timezone-qualified timestamp or null');
    const [year, month, day, hour, minute, second] = match.slice(1, 7).map(Number);
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    const date = new Date(value);
    if (year < 1 || month < 1 || month > 12 || day < 1 || day > days[month - 1]
        || hour > 23 || minute > 59 || second > 59
        || !Number.isFinite(date.getTime()) || date.getTime() <= Date.now()) {
        throw new ApiKeyInputError('expires_at must be a calendar-valid future timestamp');
    }
    return date;
}

export function parseApiKeyInput(body: unknown): ApiKeyInput {
    if (!body || typeof body !== 'object' || Array.isArray(body)) {
        throw new ApiKeyInputError('Request body must be a JSON object');
    }
    const fields = body as Record<string, unknown>;
    if (Object.keys(fields).some(field => !INPUT_FIELDS.has(field))) {
        throw new ApiKeyInputError('Unknown key issuance field');
    }
    const { name, agent_id, permissions, rate_limit, expires_at } = fields;
    if (typeof name !== 'string' || name.trim().length === 0 || name.length > 200) {
        throw new ApiKeyInputError('name must be a non-blank string of at most 200 characters');
    }
    if (agent_id !== undefined && agent_id !== null && (typeof agent_id !== 'string' || !UUID.test(agent_id))) {
        throw new ApiKeyInputError('agent_id must be a UUID or null');
    }
    const grants = permissions === undefined ? ['read', 'write'] : permissions;
    if (!isPermissionSet(grants)) {
        throw new ApiKeyInputError('permissions must be unique read, write, or admin values');
    }
    const rate = rate_limit === undefined ? 1000 : rate_limit;
    if (typeof rate !== 'number' || !Number.isInteger(rate) || rate < 1 || rate > 2147483647) {
        throw new ApiKeyInputError('rate_limit must be an integer between 1 and 2147483647');
    }
    return {
        name,
        agentId: agent_id === undefined || agent_id === null ? null : agent_id as string,
        permissions: grants,
        rateLimit: rate,
        expiresAt: expiration(expires_at),
    };
}
