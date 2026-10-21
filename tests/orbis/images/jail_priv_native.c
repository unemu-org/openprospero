/* op-gf6.24: the FreeBSD twin of jail_priv.c. run.py runs it as root in prison0, where every
 * probe succeeds (route-delete gets ESRCH from the lookup after the privilege check). System
 * values are written back as read. */
#define NATIVE 1
#include "jail_priv.c"
