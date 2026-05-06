#include <gtest/gtest.h>
#include "kepler/cook/cook.hpp"

#include <chrono>
#include <cstdint>
#include <filesystem>
#include <fstream>

namespace fs = std::filesystem;

namespace {
fs::path repo_root() { return fs::canonical(fs::current_path() / ".." / ".."); }
fs::path triangle()  { return repo_root() / "projects" / "triangle"; }
}

class CookTriangleTest : public ::testing::Test {
protected:
    fs::path output_;
    void SetUp() override {
        output_ = fs::temp_directory_path() /
                  ("kepler-cook-test-" +
                   std::to_string(::testing::UnitTest::GetInstance()->random_seed()));
        std::error_code ec;
        fs::remove_all(output_, ec);
        fs::create_directories(output_);
    }
    void TearDown() override {
        std::error_code ec;
        fs::remove_all(output_, ec);
    }
};

TEST_F(CookTriangleTest, ProducesAllArtifacts) {
    kepler::cook::CookOptions opts;
    opts.project_root = triangle();
    opts.output_dir   = output_;

    auto manifest = kepler::cook::cook(opts);
    ASSERT_TRUE(manifest.has_value());
    EXPECT_EQ(manifest->project_name, "triangle");

    EXPECT_TRUE(fs::exists(output_ / "shaders" / "triangle.vert.spv"));
    EXPECT_TRUE(fs::exists(output_ / "shaders" / "triangle.frag.spv"));
    EXPECT_TRUE(fs::exists(output_ / "scenes" / "main.scene.yaml"));
    EXPECT_TRUE(fs::exists(output_ / "manifest.yaml"));

    // .spv files should start with the SPIR-V magic word (0x07230203).
    auto check_magic = [](const fs::path& spv) {
        std::ifstream in(spv, std::ios::binary);
        uint32_t magic = 0;
        in.read(reinterpret_cast<char*>(&magic), sizeof(magic));
        EXPECT_EQ(magic, 0x07230203u) << "bad magic in " << spv;
    };
    check_magic(output_ / "shaders" / "triangle.vert.spv");
    check_magic(output_ / "shaders" / "triangle.frag.spv");
}

TEST_F(CookTriangleTest, ReRunIsAFastNoop) {
    kepler::cook::CookOptions opts;
    opts.project_root = triangle();
    opts.output_dir   = output_;

    ASSERT_TRUE(kepler::cook::cook(opts).has_value());

    // Touch the .spv files' write-times far in the past — if the cook re-runs
    // glslang, the times jump back to "now" and the test catches it.
    auto vert_spv = output_ / "shaders" / "triangle.vert.spv";
    auto epoch_plus_year = fs::file_time_type::clock::now() - std::chrono::hours(24 * 365);
    fs::last_write_time(vert_spv, epoch_plus_year);

    auto manifest2 = kepler::cook::cook(opts);
    ASSERT_TRUE(manifest2.has_value());

    auto after = fs::last_write_time(vert_spv);
    EXPECT_EQ(after, epoch_plus_year)
        << "expected vert.spv NOT to be re-cooked when sources unchanged";
}
