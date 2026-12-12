package com.horizon.core;

import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * HorizonCore — перформанс-ядро Java-клиента Horizon.
 * План B: свой код с нуля (рендерер, свет, тики) + Rust-ядра через Panama FFM.
 * Дорожная карта: docs/ROADMAP_java_client.md
 */
public final class HorizonCore implements ClientModInitializer {
    public static final String MOD_ID = "horizoncore";
    public static final Logger LOG = LoggerFactory.getLogger("HorizonCore");

    @Override
    public void onInitializeClient() {
        String version = FabricLoader.getInstance().getModContainer(MOD_ID)
                .map(c -> c.getMetadata().getVersion().getFriendlyString())
                .orElse("dev");
        LOG.info("[HorizonCore] {} v{} — init", MOD_ID, version);
        LOG.info("[HorizonCore] этап 1: ely.by вход и скины; этапы 2-4: рендер/свет/тики (миксины); этап 5: Rust-ядра (Panama FFM)");
    }
}
