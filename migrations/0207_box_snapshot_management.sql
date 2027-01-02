-- DevOps can replace or delete a pool VM's adopted snapshot after proving its
-- replacement. Physical operations verify the live VM and pool peer.
DROP TRIGGER box_images_keep_recovery ON box_images;
DROP FUNCTION box_images_keep_recovery();
