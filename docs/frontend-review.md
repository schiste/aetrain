# Aetrain frontend review

## Findings and changes

| Task | Problem observed | Change |
| --- | --- | --- |
| Start a trip | Empty totals and filters pushed search halfway down the sidebar. Mobile showed actions for an empty trip. | Put search first, collapse map filters, show starting cities from the loaded dataset and reveal trip actions after the first stop. |
| Use a phone | A small handle gave no indication of the panel’s contents. The timeline was still focusable under a collapsed panel. | Show the last stop and stop count on the toggle. Hide collapsed content from keyboard navigation. Reserve space for safe areas and enlarge search and zoom controls. |
| Find a city | Rebuilding results during map updates could interrupt selection. Keyboard selection could leave the old query in the input. | Keep unchanged options mounted, hide stale actions immediately and clear the query after selection. |
| See the route | Focusing the final city lost the previous stops. Readouts could cover the destination. | Frame the selected stops with space for controls. Use the button above zoom to fit the trip again or return to Europe with fewer than two stops. |
| Adjust filters | The city count suggested adjusting filters without opening them. The old maximum travel time could silently restrict the next city. | Make the counter open and focus filters. An unrestricted duration follows the current network. Keep a narrower user limit as the trip changes. |
| Read travel details | A partial total could look complete. The distance was a geographic estimate. | Show pending legs separately from failed legs, withhold incomplete travel totals in the stats bar and label direct kilometres. |
| Edit a long trip | Geometry and filter updates repeatedly rebuilt trip controls. | Update affected map edges and preserve itinerary inputs and stop rows during unrelated changes. |
| Leave the map idle | A pulsing marker redrew the cities layer continuously. | Remove that animation loop. Respect reduced motion during camera changes. |

## Verification

Run the following from the repository root with the web dependencies and routing WASM installed.

```sh
npm --prefix apps/web run typecheck
npm --prefix apps/web run lint
npm --prefix apps/web run build
npm --prefix apps/web run build:e2e
(cd apps/web && ./node_modules/.bin/playwright test --workers=1)
npm --prefix apps/web run e2e:europe
```

The [Europe preview](europe-preview.md) is required only for the last command.
The fixture covers URL restoration, trip editing, loading errors, keyboard interaction, filters, sharing and visual comparisons.
The full dataset check follows Edinburgh, London and Paris and checks the canvas for straight shortcuts. It also checks the optional infrastructure overlays.

The visual comparisons are specific to Chromium and the host platform. They include the bottom of the mobile viewport where the sheet actually sits. A real iOS keyboard, VoiceOver and Android TalkBack still need device testing. Map distance is the sum of direct distances between consecutive stops. Track gaps remain omitted and have a separate data audit.
