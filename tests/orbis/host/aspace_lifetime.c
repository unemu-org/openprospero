/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * Appended to test_namedobj's production lifetime harness for ASan/UBSan.
 * All objects and bytes here are synthetic host fixtures.
 */
int
main(void)
{
	for (int i = 0; i < 100; i++) {
		assert(aspace_fresh(0));
		attach_mmap_attr(0);
		attach_dynlib(0);
		attach_dmem(0);
		hold(0);
		hold_aspace(0, 0);
		hold_aspace(0, 1);
		detach(0);
		assert(aspace_refs(0) == 3);
		assert(aspace_fresh(0)); /* exec creates an independent image */
		release(0); /* old process reader no longer pins the aspace */
		assert(aspace_refs(0) == 2 && aspace_name_present(0));
		release_aspace(0);
		assert(aspace_refs(1) == 1 && aspace_name_present(1));
		churn_aspace(1);
		assert(mapped_refs(0) == 2);
		release_aspace(1); /* final release frees all old address state */
		assert(allocations(2) == 2); /* replacement process + aspace */
		assert(mapped_refs(0) == 1); /* mapping owns its own VM reference */
		drop_mapping(0);
		detach(0);
		assert(!allocations(0) && !allocations(1) && !allocations(2));
	}
	return (0);
}
