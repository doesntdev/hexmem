import { getConfig } from './config.js';
import { createApp } from './app.js';
import { closePool } from './db/connection.js';
import { runMigrations } from './db/migrate.js';
import { createEmbeddingProvider } from './services/embedding/index.js';
import { setEmbeddingProvider } from './services/embedding/runtime.js';
import { startBackgroundJobs, stopBackgroundJobs } from './services/jobs.js';
import { isMainModule } from './runtime.js';

async function main(): Promise<void> {
    const config = getConfig();
    const app = await createApp();
    app.addHook('onClose', async () => {
        stopBackgroundJobs();
        setEmbeddingProvider(null);
        await closePool();
    });
    try {
        try {
            const provider = createEmbeddingProvider({
                provider: config.embeddingProvider,
                geminiApiKey: config.geminiApiKey ?? undefined,
                openaiApiKey: config.openaiApiKey ?? undefined,
                ollamaUrl: config.ollamaUrl,
                ollamaModel: config.ollamaModel,
            });
            setEmbeddingProvider(provider);
            app.log.info(`Embedding provider: ${provider.name} (${provider.dimensions} dimensions)`);
        } catch {
            app.log.warn('Embedding provider not available. Embedding features disabled.');
        }
        app.log.info(config.autoMigrate ? 'Running database migrations...' : 'Verifying applied database migrations...');
        await runMigrations({ verifyOnly: !config.autoMigrate });
        await app.listen({ port: config.port, host: '0.0.0.0' });
        startBackgroundJobs();
    } catch (error) {
        await app.close();
        throw error;
    }
    let stopping = false;
    const shutdown = async () => {
        if (stopping) return;
        stopping = true;
        try { await app.close(); }
        catch { process.exitCode = 1; }
    };
    process.once('SIGINT', shutdown);
    process.once('SIGTERM', shutdown);
}

if (isMainModule(import.meta.url)) {
    main().catch(async () => {
        console.error('Failed to start HexMem server. Check configuration and database readiness.');
        await closePool();
        process.exitCode = 1;
    });
}
