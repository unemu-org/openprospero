/* Clean the Sony jail's POSIX IPC namespace. This is a Sony image, not a
 * native helper: mqueuefs keys names by prison root vnode, so prison0 cannot
 * remove the jail's queues even through the nullfs path. */
#include "freebsd_cleanup.c"
