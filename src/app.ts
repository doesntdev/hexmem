import Fastify from 'fastify';
import cors from '@fastify/cors';
import { getConfig } from './config.js';
import { checkConnection } from './db/connection.js';
import { authMiddleware } from './services/auth.js';
import { authorizeApiRequest } from './services/authorization.js';
import { getEmbeddingProvider } from './services/embedding/runtime.js';
import { agentRoutes } from './routes/agents.js';
import { keyRoutes } from './routes/keys.js';
import { sessionRoutes } from './routes/sessions.js';
import { searchRoutes } from './routes/search.js';
import { memoryRoutes } from './routes/memory.js';
import { edgeRoutes } from './routes/edges.js';
import { recallRoutes } from './routes/recall.js';
import { runDecaySweep } from './services/decay.js';
import { queryLogPlugin, analyticsRoutes } from './services/querylog.js';

/** Importing the application never binds a port, migrates or schedules work. */
export async function createApp() {
    // All auth, storage and provider paths share the same config source.
    const config = getConfig();
    const app = Fastify({
        logger: {
            level: config.nodeEnv === 'production' ? 'info' : 'debug',
            transport: config.nodeEnv !== 'production'
                ? { target: 'pino-pretty', options: { colorize: true } } : undefined,
        },
    });
    await app.register(cors, { origin: true, credentials: true });
    app.get('/health', async (_request, reply) => {
        const connected = await checkConnection();
        return reply.code(connected ? 200 : 503).send({
            status: connected ? 'ok' : 'degraded',
            db: connected ? 'connected' : 'disconnected',
            embedding: getEmbeddingProvider()?.name ?? 'not configured',
            timestamp: new Date().toISOString(),
        });
    });
    app.addHook('onRequest', async (request, reply) => {
        if (!request.url.startsWith('/api/')) return;
        await authMiddleware(request, reply);
    });
    app.addHook('preHandler', authorizeApiRequest);
    // Analytics hook scope is deliberately unchanged here; F11 repairs it.
    await app.register(queryLogPlugin);
    await agentRoutes(app);
    await keyRoutes(app);
    await sessionRoutes(app);
    await searchRoutes(app);
    await memoryRoutes(app);
    await edgeRoutes(app);
    await recallRoutes(app);
    await analyticsRoutes(app);
    app.post('/api/v1/decay/sweep', async (request, reply) => {
        const { agent_id } = request.body as { agent_id?: string };
        return reply.send(await runDecaySweep(agent_id));
    });
    return app;
}
