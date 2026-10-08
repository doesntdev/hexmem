import pg from 'pg';

/** Arrange historical invalid data only in the isolated runner's disposable DB.
 * Behavioral assertions stay at the HTTP interface; this helper is not a runtime API.
 */
export async function withLegacyConnection<T>(arrange: (client: pg.PoolClient) => Promise<T>): Promise<T> {
    const url = process.env.HEXMEM_TEST_DATABASE_URL;
    if (process.env.HEXMEM_TEST_DISPOSABLE !== '1' || url !== 'postgres://hexmem@127.0.0.1:5432/hexmem') {
        throw new Error('Legacy fixtures require tools/test-isolated.mjs and its disposable database');
    }
    const pool = new pg.Pool({ connectionString: url, max: 1 });
    let client: pg.PoolClient | undefined;
    try {
        client = await pool.connect();
        return await arrange(client);
    } finally {
        try { if (client) await client.query('ROLLBACK'); }
        finally { client?.release(); await pool.end(); }
    }
}

export async function seedLegacyRows(sql: string, parameters: unknown[]): Promise<void> {
    await withLegacyConnection(async client => { await client.query(sql, parameters); });
}
