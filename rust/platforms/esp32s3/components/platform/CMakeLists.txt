set(sources "")
if(CONFIG_BT_CONTROLLER_ONLY)
    set(sources "controller.c")
endif()
idf_component_register(SRCS ${sources} INCLUDE_DIRS "."
    REQUIRES freertos esp_timer esp_system esp_hw_support bt bootloader_support spi_flash esp_partition)
