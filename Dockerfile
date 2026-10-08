FROM docker.io/library/node:24.15.0-bookworm-slim AS builder
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY tsconfig.json ./
COPY src/ ./src/
COPY sdk/ ./sdk/
COPY migrations/ ./migrations/
COPY tools/build.mjs ./tools/build.mjs
RUN npm run build

FROM docker.io/library/node:24.15.0-bookworm-slim
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --omit=dev --ignore-scripts --no-audit --no-fund
COPY --from=builder --chown=node:node /app/dist ./dist
ENV NODE_ENV=production
ENV PORT=3400
USER node
EXPOSE 3400
CMD ["node", "dist/src/server.js"]
