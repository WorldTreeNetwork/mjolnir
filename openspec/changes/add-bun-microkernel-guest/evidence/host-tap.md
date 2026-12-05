# Host TAP setup, December 5, 2026

On the local Mjolnir development host, timing the complete Elixir
`Network.create_tap/1` call gave the following results in milliseconds.

| Host path | Median | p95 |
| --- | ---: | ---: |
| Original at 11d0e9b4, cold with sudo | 42.10 | 44.64 |
| Direct ip as root, pool disabled | 6.56 | 7.58 |
| Direct ip as root, warm pool | 4.79 | 5.76 |

Each mode had 10 warmups and 100 timed calls. All three ran in the same root
BEAM, in a disposable network namespace, rotating the order on each iteration.
Each call used the same VM ID. The timer included checkout or creation,
proxy-ARP setup where applicable, and installation of the guest route.
After each call the harness checked proxy ARP and deleted the link outside
the timed interval. It let the producer finish replenishing before the next
sample. The results describe individual spawns with stock available. They do
not measure sustained throughput, guest initialization or application readiness.

The baseline launched three sudo-wrapped ip commands and wrote proxy ARP
through procfs. Bypassing sudo for an already-root process saved 35.5 ms at
the median. Warming the TAP saved a further 1.8 ms. Checkout still renames
and raises the link and installs the VM-specific route. Link names survive
controller recovery and match saved hypervisor configurations.

The default production stock is four. Set `MJOLNIR_TAP_POOL_SIZE` to a value
from 0 to 64 in the controller environment and restart to change it. Zero uses
the direct cold path. Run `scripts/test-tap-pool.exs` in a disposable network
namespace to exercise parallel checkout, exhaustion, refill, route failure,
ownership on collision and restart with the pool disabled.
