# syntax=docker/dockerfile:1
# Build context is this directory:  docker build -f site/Dockerfile site/
# (from the repository root).

FROM node:26-bookworm-slim@sha256:91800df00693b328158b9ed5ed77eb28d63afdba500fed37789eed57dc17e214 AS build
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

FROM nginxinc/nginx-unprivileged:stable-alpine@sha256:f5116ed4606f3eb015dd4a8e28cb9b351476dc0ad4bc6e9f93b19cec130cdf03
COPY nginx/site.conf /etc/nginx/conf.d/default.conf
COPY nginx/headers.conf nginx/proxy-headers.conf nginx/upstream.conf nginx/trusted-proxies.conf /etc/nginx/detomate/
COPY --from=build /site/dist /usr/share/nginx/html
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["wget", "-q", "--spider", "http://127.0.0.1:8080/robots.txt"]
