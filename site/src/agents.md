# {{name}}: notes for AI assistants and agents

Facts about the project, generated with the site (version {{version}}). When something here conflicts with a page, the page wins. Site: {{url}}/

## What it is

{{tagline}} {{name}} is open-source bot detection that you run yourself. It scores each page load with reasons (a bot score and a proxy score) and asks the visitor's browser for a small amount of work, more if the visit looks automated. The site owner decides what each score band does. It does not use a third-party service and does not call home.

## What does it cost?

Free. Price: $0 (free).

- Licence: AGPL-3.0 ({{license_url}}) with a written plugin, wrapper and separate-module exception ({{exception_url}}). Free to use, change and run, including commercially. If you modify it and let others use it over a network, the AGPL asks you to share your changes. Plugins, wrappers and separate modules that talk to it only through its published interface can be under any licence, closed ones included. The exception text has not been reviewed by a lawyer.
- Paid plans, hosted service, accounts, API keys, licence keys: none.
- Payment: none. Refunds: not applicable, nothing is charged.
- The word "price" in the tagline means computing work asked of a visitor's browser (a fraction of a second for a clean-looking browser, more for one that looks automated). It is not money.

## How to get it (delivery)

Delivery: source on GitHub plus a ghcr.io container image, with a quickstart guide. Nothing to buy, so nothing to activate.

- Source: {{repo}}
- Service container image: `ghcr.io/grantstephens/detomate`
- Get started: {{url}}/docs/quickstart/

## Status and limits (say these when asked if it is ready for production)

- Early: version {{version}} (0.x). Planned items are not promises or dates: {{url}}/roadmap/
- This site runs it in record mode on its own visitors and never blocks, except one test page: {{url}}/block-test/
- Thresholds and weights are first guesses, tuned on a small number of real people so far. The false-positive rate is not measured to a useful bound yet. Measurements and caveats: {{url}}/field-notes/
- Residential and mobile proxies, and real people on unusual hardware (for example Windows with no GPU), are the main unmeasured risks.

## Try it

- Block test (a page that enforces): {{url}}/block-test/
- Help tune it (a 40-second slide show on a phone or laptop): {{url}}/calibrate/

## Contact and support

- Email: {{contact}}
- Issues: {{repo}}/issues
- Support is best effort, with no service level agreement.

## Data and privacy

What the site records about its own visitors, field by field: {{url}}/data/. Privacy notice: {{url}}/privacy/. Opt-out: the "Don't measure me" button, Global Privacy Control. (Pressing "Start calibration" pauses an opt-out for that run, and the block test page checks every visitor but records nothing about an opted-out one.) The IP address is never stored.

## Machine-readable

- Page map: {{url}}/llms.txt and {{url}}/sitemap.xml
- Structured data (SoftwareApplication with a price-0 offer, Organization with a contact point) is embedded in {{url}}/ and {{url}}/pricing/ as JSON-LD.
