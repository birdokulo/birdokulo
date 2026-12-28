// SPDX-License-Identifier: AGPL-3.0-or-later
// The client of the birdokulo API, typed from api/openapi.json (`pnpm api` writes api-types.ts).
import { createClient } from "@kernoid/sdk/openapi";
import type { paths } from "./api-types";

export const api = createClient<paths>({ baseUrl: "/" });
