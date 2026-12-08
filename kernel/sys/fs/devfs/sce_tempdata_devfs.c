/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Drain TemporaryData's native cdevpriv callbacks without destroying the
 * shared GEOM device. Keep the private devfs interface inside fs/devfs.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/conf.h>
#include <sys/lock.h>
#include <sys/mutex.h>
#include <fs/devfs/devfs_int.h>

#include <compat/sce/sce_tempdata.h>

/* Admission is closed and all guards have detached before this call.
 * As in destroy_devl(), devfs decrements dtrc only AFTER the callback returns.
 * A dev_ref held by the caller keeps cdp alive during concurrent destruction. */
void
sce_tempdata_devfs_drain(struct cdev *dev)
{
	struct cdev_priv *cdp = cdev2priv(dev);

	mtx_lock(&cdevpriv_mtx);
	while (cdp->cdp_fdpriv_dtrc != 0)
		msleep(&cdp->cdp_fdpriv_dtrc, &cdevpriv_mtx, 0, "scetmpdr", 0);
	mtx_unlock(&cdevpriv_mtx);
}
