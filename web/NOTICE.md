[English](NOTICE.md) | [简体中文](NOTICE_zh-Hans.md)

# Notice

## Upstream

The frontend interface in this directory is derived from **hamster1963/nezha-dash** and **hamster1963/nezha-dash-v2**, including their pages, layouts, and related assets, used under the Apache License 2.0.

This project is licensed under the Apache License 2.0, matching upstream; upstream copyrights belong to hamster1963 and the contributors of the nezha-dash project.

The `/admin` console layout, navigation, tables, and dialogs reference the official Nezha admin frontend [nezhahq/admin-frontend](https://github.com/nezhahq/admin-frontend), licensed under the WTFPL.

The admin console lives under `src/admin/`, uses its own components and styles, and connects to the Lanx admin API.

The overview illustration (`public/blog-man.webp`) as well as the static world map data and country center coordinates table (`src/lib/geo/`) come from hamster1963/nezha-dash under its license.

The Inter font is self-hosted via `@fontsource/inter` under the SIL Open Font License 1.1.

`font-logos` is licensed under the Unlicense.

`flag-icons`, `country-flag-icons`, and `i18n-iso-countries` are licensed under the MIT License.

`d3-geo` is licensed under the ISC License.

## Summary of Modifications

- **Data layer**: The frontend calls the Lanx HTTP API directly. Public views read `GET /api/v1/public/config`, `GET /api/v1/public/agents`, `GET /api/v1/public/agents/{id}`, and the corresponding public history, online history, and traffic endpoints as well as `GET /api/v1/public/services`.<br>Authenticated views use the private agent and admin endpoints, including `GET /api/v1/agents`, private history, online history, and traffic endpoints, as well as the admin agent routes.
- **Header and footer**: The header uses content from site settings; the footer is replaced with a link to this repository and the Lanx version.
- **Locales**: Selected and rewrote parts of the locale files.
- **Dependencies**: The frontend uses React Router, TanStack Query, Recharts, Radix UI, cmdk, Tailwind CSS, lucide-react, Heroicons, `d3-geo`, `country-flag-icons`, `flag-icons`, `font-logos`, and `i18n-iso-countries`.

## Retained Third-Party Components

The shadcn/ui components under `src/components/ui`, along with Radix UI, Recharts, lucide-react, Heroicons, cmdk, Tailwind CSS, clsx, tailwind-merge, and class-variance-authority, retain their respective licenses.
