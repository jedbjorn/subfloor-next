-- The original converter has its own presets. Existing quick previews keep
-- their profile and palette, including when an older client saves settings.
ALTER TABLE operators
    ADD COLUMN converter_profile text NOT NULL DEFAULT 'doc'
        CHECK (converter_profile IN ('doc','deck')),
    ADD COLUMN converter_style text NOT NULL DEFAULT 'dossier'
        CHECK (converter_style IN ('editorial','bauhaus','terminal','atelier','dossier',
            'risograph','almanac','neongrid','manuscript','expose','drafting','canopy',
            'sorbet','riviera')),
    ADD COLUMN converter_direct boolean NOT NULL DEFAULT false;
