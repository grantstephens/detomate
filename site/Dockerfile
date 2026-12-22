# syntax=docker/dockerfile:1
# Build context is this directory:  docker build -f site/Dockerfile site/
# (from the repository root).

FROM node:22-bookworm-slim AS build
# Local testing only: BUILD_ARGS=--include-placeholders CHECK_ARGS=--allow-missing
ARG BUILD_ARGS=""
ARG CHECK_ARGS=""
WORKDIR /site
COPY package.json package-lock.json ./
RUN npm ci
COPY site.json content-dates.json build.mjs check.mjs ./
COPY src ./src
COPY content ./content
# The build fails on a broken link, so a broken page never becomes an image.
RUN node build.mjs ${BUILD_ARGS} && node check.mjs ${CHECK_ARGS}

FROM nginxinc/nginx-unprivileged:stable-alpine
COPY nginx/site.conf /etc/nginx/conf.d/default.conf
COPY nginx/headers.conf nginx/proxy-headers.conf nginx/upstream.conf nginx/trusted-proxies.conf /etc/nginx/detomate/
COPY --from=build /site/dist /usr/share/nginx/html
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["wget", "-q", "--spider", "http://127.0.0.1:8080/robots.txt"]
